use super::{conflict, invalid, nonce, Entry, Identity, Stamp};
use std::ffi::{CStr, CString};
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
use libc::{
    renameat2 as rename_native, RENAME_EXCHANGE as EXCHANGE, RENAME_NOREPLACE as NO_REPLACE,
};
#[cfg(target_os = "macos")]
use libc::{renameatx_np as rename_native, RENAME_EXCL as NO_REPLACE, RENAME_SWAP as EXCHANGE};

fn entry(handle: File, directory: bool) -> io::Result<Entry> {
    let metadata = handle.metadata()?;
    if directory && !metadata.is_dir()
        || !directory && (!metadata.is_file() || metadata.nlink() != 1)
    {
        return Err(invalid(
            "Erwartet wird ein regulärer, eindeutiger Dateisystemeintrag",
        ));
    }
    Ok(Entry {
        handle,
        stamp: Stamp {
            identity: Identity {
                volume: metadata.dev(),
                file: metadata.ino() as u128,
            },
            length: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec() as u32),
        },
    })
}

pub(super) fn validate_path(path: &Path) -> io::Result<()> {
    if path
        .file_name()
        .is_some_and(|name| name.as_bytes().starts_with(b".hbk-"))
    {
        return Err(invalid(
            "Dateiname ist für interne Ausgabedateien reserviert",
        ));
    }
    Ok(())
}

pub(super) fn validate_volume(_: &File) -> io::Result<()> {
    Ok(())
}

pub(super) fn open_directory(path: &Path) -> io::Result<Entry> {
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(path)?;
    entry(handle, true)
}

pub(super) fn open_regular(path: &Path) -> io::Result<Entry> {
    let handle = OpenOptions::new()
        .read(true)
        // Ein unerwartetes FIFO darf die Prüfung nicht blockieren.
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    entry(handle, false)
}

pub(super) fn create_private_directory(path: &Path) -> io::Result<Entry> {
    DirBuilder::new().mode(0o700).create(path)?;
    open_directory(path)
}

pub(super) fn create_output(path: &Path) -> io::Result<Entry> {
    let handle = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    entry(handle, false)
}

pub(super) struct Lease {
    directory: PathBuf,
    locked: Entry,
    marker: PathBuf,
    marker_id: Option<Identity>,
}

const LEASE_PREFIX: &str = ".hbk-reservation-";

fn has_marker(directory: &File, name: &CStr) -> io::Result<bool> {
    let mut metadata = MaybeUninit::uninit();
    let result = unsafe {
        libc::fstatat(
            directory.as_raw_fd(),
            name.as_ptr(),
            metadata.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if result == 0 {
        let metadata = unsafe { metadata.assume_init() };
        Ok(metadata.st_mode & libc::S_IFMT == libc::S_IFREG && metadata.st_nlink == 1)
    } else {
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::NotFound => Ok(false),
            _ => Err(error),
        }
    }
}

fn create_marker(directory: &File, name: &CStr) -> io::Result<Identity> {
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_fd(fd) };
    Ok(entry(file, false)?.stamp.identity)
}

pub(super) fn lease(target: &Path, parent: &Entry) -> io::Result<Lease> {
    let parent_path = target.parent().expect("Ziel hat einen Elternpfad");
    let registry = open_directory(parent_path)?;
    if registry.stamp.identity != parent.stamp.identity {
        return Err(conflict(
            "Der Elternpfad des Ausgabeziels hat sich geändert",
        ));
    }

    // Das Elternverzeichnis serialisiert nur Prüfung und Reservierung.
    // Während des Exports hält der Prozess die Sperre auf seinem eigenen
    // Reservierungsordner. Der Kernel gibt sie auch bei SIGKILL frei.
    registry.handle.lock()?;
    let name = target.file_name().expect("Dateiname wurde geprüft");
    let marker_name = CString::new(name.as_bytes())?;
    for candidate in fs::read_dir(parent_path)? {
        let candidate = candidate?;
        if !candidate.file_name().to_str().is_some_and(|name| {
            name.strip_prefix(LEASE_PREFIX)
                .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        }) {
            continue;
        }
        let directory = match open_directory(&candidate.path()) {
            Ok(directory) => directory,
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error),
        };
        if !has_marker(&directory.handle, &marker_name)? {
            continue;
        }
        match directory.handle.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(conflict(
                    "Ein anderer Export verwendet bereits dieses Ausgabeziel",
                ));
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }

    // Der Name bleibt unverändert. Damit gelten Längenlimit, Großschreibung
    // und Unicode-Regeln des Zielvolumes auch für die Reservierung.
    let directory = parent_path.join(format!("{LEASE_PREFIX}{}", nonce()?));
    let mut lease = Lease {
        marker: directory.join(name),
        locked: create_private_directory(&directory)?,
        directory,
        marker_id: None,
    };
    lease.locked.handle.lock()?;
    lease.marker_id = Some(create_marker(&lease.locked.handle, &marker_name)?);
    Ok(lease)
}

impl Drop for Lease {
    fn drop(&mut self) {
        let directory_id = &self.locked.stamp.identity;
        if !open_directory(&self.directory).is_ok_and(|entry| &entry.stamp.identity == directory_id)
        {
            return;
        }
        if let Some(marker_id) = &self.marker_id {
            let _ = remove_owned(&self.marker, marker_id, false);
        }
        let _ = remove_owned(&self.directory, directory_id, true);
    }
}

pub(super) fn sync_output(path: &Path, expected: &Identity) -> io::Result<()> {
    let entry = open_regular(path)?;
    if &entry.stamp.identity != expected {
        return Err(conflict("Staging-Datei wurde ausgetauscht"));
    }
    entry.handle.sync_all()
}

fn rename(from: &Path, to: &Path, flags: u32) -> io::Result<()> {
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    if unsafe {
        rename_native(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            flags,
        )
    } == 0
    {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(super) fn install_new(from: &Path, to: &Path, expected: &Identity) -> io::Result<()> {
    if &open_regular(from)?.stamp.identity != expected {
        return Err(conflict("Staging-Datei wurde ausgetauscht"));
    }
    rename(from, to, NO_REPLACE)
}

pub(super) fn backup_path<'a>(_: &Path, from: &'a Path) -> &'a Path {
    from
}

pub(super) fn replace(
    from: &Path,
    to: &Path,
    _: &Path,
    previous: &Stamp,
    expected: &Identity,
    preserve: &mut bool,
) -> io::Result<(Stamp, Option<Identity>)> {
    replace_with(from, to, previous, expected, preserve, || Ok(()))
}

fn replace_with(
    from: &Path,
    to: &Path,
    previous: &Stamp,
    expected: &Identity,
    preserve: &mut bool,
    before_exchange: impl FnOnce() -> io::Result<()>,
) -> io::Result<(Stamp, Option<Identity>)> {
    *preserve = false;
    let staged = open_regular(from)?.stamp;
    if &staged.identity != expected {
        return Err(conflict("Staging-Datei wurde ausgetauscht"));
    }
    if &open_regular(to)?.stamp != previous {
        return Err(conflict("Das bestätigte Ziel hat sich geändert"));
    }
    before_exchange()?;
    rename(from, to, EXCHANGE)?;
    *preserve = true;
    let displaced = open_regular(from).map_err(|error| {
        exchange_conflict(
            from,
            to,
            previous,
            &staged,
            &format!("Die verdrängte Datei konnte nicht geprüft werden ({error})"),
        )
    })?;
    if &displaced.stamp != previous {
        if rollback_exchange(from, to, &displaced.stamp, &staged).is_ok() {
            *preserve = false;
            return Err(conflict(
                "Das Ausgabeziel wurde während der Übernahme geändert. Die verdrängte Datei liegt wieder am Ziel",
            ));
        }
        return Err(exchange_conflict(
            from,
            to,
            previous,
            &staged,
            "Die verdrängte Datei weicht von der bestätigten Datei ab. Der Rücktausch konnte nicht sicher abgeschlossen werden",
        ));
    }
    Ok((displaced.stamp, None))
}

fn rollback_exchange(from: &Path, to: &Path, displaced: &Stamp, staged: &Stamp) -> io::Result<()> {
    if &open_regular(from)?.stamp != displaced || &open_regular(to)?.stamp != staged {
        return Err(conflict("Ein Eintrag wurde vor dem Rücktausch geändert"));
    }
    rename(from, to, EXCHANGE)?;
    if &open_regular(from)?.stamp != staged || &open_regular(to)?.stamp != displaced {
        return Err(conflict("Ein Eintrag wurde beim Rücktausch geändert"));
    }
    Ok(())
}

fn exchange_conflict(
    from: &Path,
    to: &Path,
    previous: &Stamp,
    staged: &Stamp,
    reason: &str,
) -> io::Error {
    let describe = |path| match open_regular(path) {
        Ok(entry) if &entry.stamp == previous => "bestätigte Ausgabe".to_owned(),
        Ok(entry) if &entry.stamp == staged => "kodierte Ausgabe".to_owned(),
        Ok(entry) => format!(
            "abweichende Datei (Gerät {}, Inode {})",
            entry.stamp.identity.volume, entry.stamp.identity.file
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => "fehlt".to_owned(),
        Err(error) => format!("nicht prüfbar ({error})"),
    };
    conflict(&format!(
        "{reason}. Ziel {} ({}) und Wiederherstellungsdatei {} ({})",
        to.display(),
        describe(to),
        from.display(),
        describe(from)
    ))
}

pub(super) fn remove_owned(path: &Path, expected: &Identity, directory: bool) -> io::Result<()> {
    let open = if directory {
        open_directory
    } else {
        open_regular
    };
    if &open(path)?.stamp.identity != expected {
        return Err(conflict("Fremde Datei bleibt erhalten"));
    }
    let quarantine = path.with_file_name(format!(".hbk-clean-{}", nonce()?));
    rename(path, &quarantine, NO_REPLACE)?;
    let result = if &open(&quarantine)?.stamp.identity != expected {
        Err(conflict("Fremde Datei bleibt erhalten"))
    } else if directory {
        fs::remove_dir(&quarantine)
    } else {
        fs::remove_file(&quarantine)
    };
    if result.is_err() {
        let _ = rename(&quarantine, path, NO_REPLACE);
    }
    result
}

pub(super) fn work_path(parent: &Path, _: &Path) -> io::Result<PathBuf> {
    Ok(parent.join(format!(".hbk-stage-{}", nonce()?)))
}

pub(super) fn recover(_: &Path, _: &[(PathBuf, Identity)]) -> io::Result<()> {
    Ok(())
}

pub(super) fn finish_replacement(_: &Path, _: Option<&Identity>) -> io::Result<()> {
    Ok(())
}

pub(super) fn remove_backup(path: &Path, expected: &Stamp) -> io::Result<()> {
    if &open_regular(path)?.stamp != expected {
        return Err(conflict("Sicherung hat sich geändert"));
    }
    remove_owned(path, &expected.identity, false)
}

pub(super) fn check_stage_available(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_concurrent_target_replaced_during_exchange() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("Buch.m4b");
        let staged = root.path().join("Staging.m4b");
        let original = root.path().join("Original.m4b");
        let intruder = root.path().join("Dazwischen.m4b");
        fs::write(&target, "bestätigte Ausgabe".as_bytes()).unwrap();
        fs::write(&staged, b"kodierte Ausgabe").unwrap();
        fs::write(&intruder, b"zwischenzeitliche Ausgabe").unwrap();
        let previous = open_regular(&target).unwrap().stamp;
        let expected = open_regular(&staged).unwrap().stamp.identity;
        let mut preserve = true;

        let error = replace_with(
            &staged,
            &target,
            &previous,
            &expected,
            &mut preserve,
            || {
                fs::rename(&target, &original)?;
                fs::rename(&intruder, &target)
            },
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("liegt wieder am Ziel"),
            "{error}"
        );
        assert!(!preserve);
        assert_eq!(fs::read(staged).unwrap(), b"kodierte Ausgabe");
        assert_eq!(fs::read(target).unwrap(), b"zwischenzeitliche Ausgabe");
        assert_eq!(fs::read(original).unwrap(), "bestätigte Ausgabe".as_bytes());
    }

    #[test]
    fn leaves_both_paths_intact_when_rollback_no_longer_matches() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("Buch.m4b");
        let staged = root.path().join("Staging.m4b");
        fs::write(&target, b"kodierte Ausgabe").unwrap();
        fs::write(&staged, b"verdraengte Ausgabe").unwrap();
        let displaced = open_regular(&staged).unwrap().stamp;
        let encoded = open_regular(&target).unwrap().stamp;
        fs::write(&target, b"erneut bearbeitete Ausgabe").unwrap();

        assert!(rollback_exchange(&staged, &target, &displaced, &encoded).is_err());
        assert_eq!(fs::read(&staged).unwrap(), b"verdraengte Ausgabe");
        assert_eq!(fs::read(&target).unwrap(), b"erneut bearbeitete Ausgabe");
        let report = exchange_conflict(
            &staged,
            &target,
            &displaced,
            &encoded,
            "Rücktausch gescheitert",
        )
        .to_string();
        assert!(report.contains(&format!("Ziel {} (abweichende Datei", target.display())));
        assert!(report.contains(&format!(
            "Wiederherstellungsdatei {} (bestätigte Ausgabe)",
            staged.display()
        )));
    }
}
