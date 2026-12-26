use std::fs::File;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "destination/unix.rs"]
mod native;
#[cfg(windows)]
#[path = "destination/windows.rs"]
mod native;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Identity {
    volume: u64,
    file: u128,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Stamp {
    identity: Identity,
    length: u64,
    modified: (i64, u32),
}

#[derive(Debug)]
struct Entry {
    handle: File,
    stamp: Stamp,
}

#[derive(Clone, Debug)]
pub struct Destination {
    path: PathBuf,
    parents: Vec<(PathBuf, Identity)>,
    target: Option<Arc<Entry>>,
}

impl Destination {
    /// Hält den beim Bestätigen vorgefundenen Zielzustand fest.
    pub fn snapshot(path: &Path) -> Result<Self, String> {
        Self::inspect(path).map_err(|error| {
            format!(
                "Ausgabeziel {} kann nicht geprüft werden: {error}",
                path.display()
            )
        })
    }

    fn inspect(path: &Path) -> io::Result<Self> {
        if path.file_name().is_none() {
            return Err(invalid("Dateiname fehlt"));
        }
        let path = std::path::absolute(path)?;
        if path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        {
            return Err(invalid(
                "Übergeordnete Pfadsegmente sind im Ausgabeziel unzulässig",
            ));
        }
        native::validate_path(&path)?;
        let mut parents = Vec::new();
        for directory in path
            .ancestors()
            .skip(1)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let entry = native::open_directory(directory)?;
            parents.push((directory.to_owned(), entry.stamp.identity));
        }
        native::recover(&path, &parents)?;
        let target = inspect_file(&path)?.map(Arc::new);
        Ok(Self {
            path,
            parents,
            target,
        })
    }

    pub fn exists(&self) -> bool {
        self.target.is_some()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn pin_parents(&self) -> io::Result<Vec<Entry>> {
        let mut pinned = Vec::new();
        for (path, expected) in &self.parents {
            let directory = native::open_directory(path)?;
            if &directory.stamp.identity != expected {
                return Err(conflict(
                    "Der Elternpfad des Ausgabeziels hat sich geändert",
                ));
            }
            pinned.push(directory);
        }
        Ok(pinned)
    }

    fn check_target(&self) -> io::Result<()> {
        let actual = inspect_file(&self.path)?;
        if self.target.as_ref().map(|entry| &entry.stamp)
            != actual.as_ref().map(|entry| &entry.stamp)
        {
            return Err(conflict(
                "Das Ausgabeziel hat sich seit der Bestätigung geändert",
            ));
        }
        Ok(())
    }

    /// Reserviert das Ziel und erstellt eine vorab exklusiv angelegte Datei
    /// für FFmpeg auf demselben Volume.
    pub fn stage(&self) -> Result<StagedFile, String> {
        self.prepare().map_err(|error| {
            format!(
                "Ausgabeziel {} kann nicht reserviert werden: {error}",
                self.path.display()
            )
        })
    }

    fn prepare(&self) -> io::Result<StagedFile> {
        let parents = self.pin_parents()?;
        let parent = self
            .path
            .parent()
            .expect("Ausgabeziel besitzt ein Elternverzeichnis");
        let parent_entry = parents.last().expect("Elternpfad besitzt eine Wurzel");
        native::validate_volume(&parent_entry.handle)?;
        let lease = native::lease(&self.path, parent_entry)?;
        native::check_stage_available(&self.path)?;
        self.check_target()?;
        let work = native::work_path(parent, &self.path)?;
        let directory = native::create_private_directory(&work)?;
        let path = work.join("ausgabe.m4b");
        let mut staged = StagedFile {
            destination: self.clone(),
            path,
            work,
            directory: Some(directory),
            entry: None,
            preserve: false,
            _lease: lease,
            _parents: parents,
        };
        staged.entry = Some(native::create_output(&staged.path)?);
        Ok(staged)
    }
}

pub struct StagedFile {
    destination: Destination,
    path: PathBuf,
    work: PathBuf,
    directory: Option<Entry>,
    entry: Option<Entry>,
    preserve: bool,
    _lease: native::Lease,
    _parents: Vec<Entry>,
}

impl StagedFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Veröffentlicht das Ergebnis exklusiv oder ersetzt das bestätigte Ziel
    /// mit Sicherung. Bei Konflikten bleibt der Wiederherstellungspfad erhalten.
    pub fn commit(mut self) -> Result<(), String> {
        self.publish().map_err(|error| {
            if self.preserve {
                format!(
                    "Ausgabeziel {} konnte nicht sicher übernommen werden: {error}. Wiederherstellung in {}",
                    self.destination.path.display(),
                    self.work.display(),
                )
            } else {
                format!("Ausgabeziel {} konnte nicht veröffentlicht werden: {error}", self.destination.path.display())
            }
        })
    }

    fn publish(&mut self) -> io::Result<()> {
        self.destination.pin_parents()?;
        self.check_directory()?;
        let expected = &self
            .entry
            .as_ref()
            .expect("Staging-Datei wurde erstellt")
            .stamp
            .identity;
        native::sync_output(&self.path, expected)?;
        self.destination.check_target()?;
        let target = &self.destination.path;
        let Some(previous) = &self.destination.target else {
            return native::install_new(&self.path, target, expected);
        };
        let backup = self.work.join("vorherige-ausgabe");
        self.preserve = true;
        let (displaced, journal) = native::replace(
            &self.path,
            target,
            &backup,
            &previous.stamp,
            expected,
            &mut self.preserve,
        )?;
        if displaced != previous.stamp {
            return Err(conflict(
                "Verdrängte Datei stimmt nicht mit der Bestätigung überein",
            ));
        }
        if native::open_regular(target)?.stamp.identity != *expected {
            return Err(conflict(
                "Das Ausgabeziel wurde nach der Übernahme erneut geändert",
            ));
        }
        native::remove_backup(native::backup_path(&backup, &self.path), &displaced)?;
        native::finish_replacement(target, journal.as_ref())?;
        self.preserve = false;
        Ok(())
    }

    fn check_directory(&self) -> io::Result<()> {
        let expected = self
            .directory
            .as_ref()
            .expect("Staging-Ordner wurde erstellt");
        if native::open_directory(&self.work)?.stamp.identity != expected.stamp.identity {
            return Err(conflict("Staging-Ordner wurde ausgetauscht"));
        }
        Ok(())
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if self.preserve
            || self.destination.pin_parents().is_err()
            || self.check_directory().is_err()
        {
            return;
        }
        if let Some(entry) = self.entry.take() {
            let identity = entry.stamp.identity;
            drop(entry.handle);
            let _ = native::remove_owned(&self.path, &identity, false);
        }
        if let Some(directory) = self.directory.take() {
            let identity = directory.stamp.identity;
            drop(directory.handle);
            let _ = native::remove_owned(&self.work, &identity, true);
        }
    }
}

fn inspect_file(path: &Path) -> io::Result<Option<Entry>> {
    match native::open_regular(path) {
        Ok(entry) => Ok(Some(entry)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn nonce() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(format!("{:032x}", u128::from_ne_bytes(bytes)))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn conflict(message: &str) -> io::Error {
    io::Error::other(message)
}
