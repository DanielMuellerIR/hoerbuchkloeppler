use super::{conflict, invalid, nonce, Entry, Identity, Stamp};
use std::ffi::CString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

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
    path: PathBuf,
    entry: Entry,
}

pub(super) fn lease(target: &Path) -> io::Result<Lease> {
    let mut name = std::ffi::OsString::from(".hbk-lease-");
    name.push(target.file_name().expect("Dateiname wurde geprüft"));
    let path = target.with_file_name(name);
    let entry = create_output(&path)?;
    Ok(Lease { path, entry })
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = remove_owned(&self.path, &self.entry.stamp.identity, false);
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
        libc::renameatx_np(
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
    rename(from, to, libc::RENAME_EXCL)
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
    *preserve = false;
    if &open_regular(from)?.stamp.identity != expected {
        return Err(conflict("Staging-Datei wurde ausgetauscht"));
    }
    if &open_regular(to)?.stamp != previous {
        return Err(conflict("Das bestätigte Ziel hat sich geändert"));
    }
    rename(from, to, libc::RENAME_SWAP)?;
    *preserve = true;
    Ok((open_regular(from)?.stamp, None))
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
    rename(path, &quarantine, libc::RENAME_EXCL)?;
    let result = if &open(&quarantine)?.stamp.identity != expected {
        Err(conflict("Fremde Datei bleibt erhalten"))
    } else if directory {
        fs::remove_dir(&quarantine)
    } else {
        fs::remove_file(&quarantine)
    };
    if result.is_err() {
        let _ = rename(&quarantine, path, libc::RENAME_EXCL);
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
