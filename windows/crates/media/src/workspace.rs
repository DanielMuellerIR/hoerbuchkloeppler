//! Privater Medien-Arbeitsordner. Die Bereinigung folgt keinem Ersatzordner.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

pub(super) use native::file_id;

struct Entry {
    pin: File,
    id: (u64, u128),
}

pub(super) struct Workspace {
    directory: PathBuf,
    entry: Option<Entry>,
}

impl Workspace {
    pub(super) fn create() -> io::Result<Self> {
        let root = std::env::temp_dir().canonicalize()?;
        Self::create_under(&root, "hbk-media-")
    }

    fn create_under(root: &Path, prefix: &str) -> io::Result<Self> {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
        let directory = root.join(format!("{prefix}{:032x}", u128::from_le_bytes(bytes)));
        native::create(&directory)?;
        let entry = native::inspect(&directory)?;
        Ok(Self {
            directory,
            entry: Some(entry),
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.directory
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let Some(entry) = self.entry.take() else {
            return;
        };
        let id = entry.id;
        if !matches!(native::inspect(&self.directory), Ok(current) if current.id == id) {
            return;
        }
        let Some(parent) = self.directory.parent() else {
            return;
        };
        // Die zweite Identitätsprüfung nach dem atomaren Umbenennen schließt
        // das Rennen zwischen Pfadprüfung und Umbenennen aus. Ein getauschtes
        // Verzeichnis bleibt erhalten.
        let Ok(mut quarantine) = Self::create_under(parent, "hbk-media-cleanup-") else {
            return;
        };
        let quarantined = quarantine.path().join("work");
        drop(entry.pin);
        let moved = fs::rename(&self.directory, &quarantined).is_ok();
        if moved && matches!(native::inspect(&quarantined), Ok(current) if current.id == id) {
            let _ = fs::remove_dir_all(&quarantined);
        }
        if let Some(quarantine_entry) = quarantine.entry.take() {
            if matches!(native::inspect(quarantine.path()), Ok(current) if current.id == quarantine_entry.id)
            {
                drop(quarantine_entry.pin);
                // Bei einem Namenskonflikt bleibt der nichtleere Ordner
                // erhalten. Hier nie rekursiv entfernen.
                let _ = fs::remove_dir(quarantine.path());
            }
        }
    }
}

#[cfg(unix)]
mod native {
    use super::{fs, io, Entry, File, Path};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

    pub(super) fn create(path: &Path) -> io::Result<()> {
        fs::DirBuilder::new().mode(0o700).create(path)
    }

    pub(super) fn inspect(path: &Path) -> io::Result<Entry> {
        let pin: File = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?;
        Ok(Entry {
            id: file_id(&pin)?,
            pin,
        })
    }

    pub(crate) fn file_id(pin: &File) -> io::Result<(u64, u128)> {
        let metadata = pin.metadata()?;
        Ok((metadata.dev(), u128::from(metadata.ino())))
    }
}

#[cfg(windows)]
mod native {
    use super::{fs, io, Entry, File, Path};
    use std::mem::size_of;
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateDirectoryW, FileIdInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    pub(super) fn create(path: &Path) -> io::Result<()> {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // Besitzer/SYSTEM statt der möglicherweise freizügigen Temp-ACL.
        let acl: Vec<u16> = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)\0"
            .encode_utf16()
            .collect();
        let mut descriptor = null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                acl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let created = unsafe { CreateDirectoryW(path.as_ptr(), &attributes) };
        let result = if created == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        unsafe { LocalFree(descriptor) };
        result
    }

    pub(super) fn inspect(path: &Path) -> io::Result<Entry> {
        use std::os::windows::fs::MetadataExt;
        // Solange das Handle offen ist, kann der Arbeitsordner nicht durch
        // einen neuen Eintrag gleichen Namens ersetzt werden.
        let pin = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let attributes = pin.metadata()?.file_attributes();
        if attributes & FILE_ATTRIBUTE_DIRECTORY == 0
            || attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(io::Error::other("Arbeitsordner wurde umgeleitet"));
        }
        Ok(Entry {
            id: file_id(&pin)?,
            pin,
        })
    }

    pub(crate) fn file_id(pin: &File) -> io::Result<(u64, u128)> {
        let mut id = FILE_ID_INFO::default();
        if unsafe {
            GetFileInformationByHandleEx(
                pin.as_raw_handle(),
                FileIdInfo,
                (&mut id as *mut FILE_ID_INFO).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok((
            id.VolumeSerialNumber,
            u128::from_le_bytes(id.FileId.Identifier),
        ))
    }
}
