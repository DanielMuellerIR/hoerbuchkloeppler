use std::fs::File;
use std::io;
use std::path::Path;

#[cfg(unix)]
pub(super) fn acquire(parent: &Path) -> io::Result<File> {
    let directory = File::open(parent)?;
    directory.lock()?;
    Ok(directory)
}

#[cfg(windows)]
pub(super) fn acquire(parent: &Path) -> io::Result<SaveLock> {
    use super::windows_file_id;
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    use std::ptr::null;
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject, INFINITE};

    let directory = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(parent)?;
    let (volume, index_high, index_low) = windows_file_id(&directory)?;
    // Eine Verzeichnis-ID erfasst auch unterschiedliche Schreibweisen und
    // Pfad-Aliase. Der Mutex bleibt beim atomaren Ersetzen einer Datei gültig.
    let name: Vec<_> =
        format!(r"Global\HbkProjectSave-{volume:08x}-{index_high:08x}{index_low:08x}")
            .encode_utf16()
            .chain([0])
            .collect();
    let mutex = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    if mutex.is_null() {
        return Err(io::Error::last_os_error());
    }
    match unsafe { WaitForSingleObject(mutex, INFINITE) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(SaveLock {
            mutex,
            _directory: directory,
        }),
        _ => {
            let error = io::Error::last_os_error();
            unsafe { CloseHandle(mutex) };
            Err(error)
        }
    }
}

#[cfg(windows)]
pub(super) struct SaveLock {
    mutex: windows_sys::Win32::Foundation::HANDLE,
    _directory: File,
}

#[cfg(windows)]
impl Drop for SaveLock {
    fn drop(&mut self) {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::ReleaseMutex};
        unsafe {
            ReleaseMutex(self.mutex);
            CloseHandle(self.mutex);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Book;
    use std::env;
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn save_rechecks_revision_under_process_lock() {
        const CHILD_TARGET: &str = "HBK_TEST_CONCURRENT_PROJECT_TARGET";
        if let Some(path) = env::var_os(CHILD_TARGET) {
            let path = PathBuf::from(path);
            let (mut book, revision) = Book::load_revision(&path).unwrap();
            book.metadata.title = "Speicherung aus dem Kindprozess".into();
            fs::create_dir(path.with_extension("bereit")).unwrap();
            let error = book.save_revision(&path, Some(&revision)).unwrap_err();
            assert!(error.contains("seit dem Öffnen geändert"), "{error}");
            return;
        }

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("Buch.hkproject");
        Book::default().save(&path).unwrap();
        let guard = acquire(root.path()).unwrap();
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "project::save_lock::tests::save_rechecks_revision_under_process_lock",
            ])
            .env(CHILD_TARGET, &path)
            .spawn()
            .unwrap();
        let ready = path.with_extension("bereit");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready.exists() && child.try_wait().unwrap().is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        if !ready.exists() {
            let _ = child.kill();
            child.wait().unwrap();
            panic!("Das Kind hat keine Projektfassung geladen");
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let waited = child.try_wait().unwrap().is_none();

        // Simuliert die Veröffentlichung einer anderen Fassung durch den
        // Prozess, der die Sperre bereits hat.
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"\n")
            .unwrap();
        let current = Book::revision(&path).unwrap();
        drop(guard);
        assert!(child.wait().unwrap().success());
        assert!(waited);
        assert_eq!(Book::revision(&path).unwrap(), current);
    }
}
