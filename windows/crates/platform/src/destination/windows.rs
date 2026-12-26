use super::{conflict, invalid, nonce, Entry, Identity, Stamp};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    LocalFree, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::*;

const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
const OPEN_ENTRY: u32 = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS;
const UNEXPECTED_ATTRIBUTES: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
const JOURNAL: &str = "wiederherstellung";
const BACKUP: &str = "vorherige-ausgabe";
const LEASE_PREFIX: &str = ".hbk-lease-";
const JOURNAL_PREFIX: &str = ".hbk-recovery-";
const NTFS_NAME_LIMIT: usize = 255;

fn checked(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut buffer: Vec<_> = path.as_os_str().encode_wide().collect();
    if buffer.contains(&0) {
        return Err(invalid("Pfad enthält ein Nullzeichen"));
    }
    let ordinary = ['\\' as u16, '\\' as u16, '?' as u16, '\\' as u16];
    if !buffer.starts_with(&ordinary) {
        buffer.splice(..0, ordinary);
    }
    buffer.push(0);
    Ok(buffer)
}

pub(super) fn validate_path(path: &Path) -> io::Result<()> {
    let mut parts = path.components();
    let prefix = parts.next();
    if !matches!(
        prefix,
        Some(Component::Prefix(value)) if matches!(value.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    ) {
        return Err(invalid(
            "Nur Pfade auf lokalen Laufwerken werden unterstützt",
        ));
    }
    if parts.next() != Some(Component::RootDir) {
        return Err(invalid("Ein absoluter Laufwerkspfad ist erforderlich"));
    }
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(invalid("Unerwartetes Pfadsegment"));
        };
        let name = name.to_string_lossy();
        if name.ends_with(['.', ' ']) || name.chars().any(|c| c < ' ' || ":<>\"|?*/\\".contains(c))
        {
            return Err(invalid(
                "Ausgabeziel enthält einen ungültigen Windows-Dateinamen",
            ));
        }
        let base = name
            .split('.')
            .next()
            .unwrap_or(&name)
            .trim_end()
            .to_ascii_uppercase();
        if matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            base.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) {
            return Err(invalid("Reservierter Windows-Gerätename"));
        }
    }
    if path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
        .starts_with(".hbk-")
    {
        return Err(invalid(
            "Dateiname ist für interne Ausgabedateien reserviert",
        ));
    }
    let root = path
        .ancestors()
        .last()
        .expect("Laufwerkswurzel wurde geprüft");
    // GetDriveTypeW liefert 3 für lokale Festplatten. Auch zugeordnete Laufwerke ablehnen.
    if unsafe { GetDriveTypeW(wide(root)?.as_ptr()) } != 3 {
        return Err(invalid("Ausgabe erfordert ein lokales Windows-Laufwerk"));
    }
    Ok(())
}

fn open(path: &Path, access: u32, sharing: u32, disposition: u32, flags: u32) -> io::Result<File> {
    let path = wide(path)?;
    let raw = unsafe {
        CreateFileW(
            path.as_ptr(),
            access,
            sharing,
            null(),
            disposition,
            flags,
            null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_handle(raw) })
}

fn info<T: Default>(handle: &File, class: FILE_INFO_BY_HANDLE_CLASS) -> io::Result<T> {
    let mut value = T::default();
    checked(unsafe {
        GetFileInformationByHandleEx(
            handle.as_raw_handle(),
            class,
            (&mut value as *mut T).cast(),
            size_of::<T>() as u32,
        )
    })?;
    Ok(value)
}

fn entry(handle: File, directory: bool) -> io::Result<Entry> {
    let basic: FILE_BASIC_INFO = info(&handle, FileBasicInfo)?;
    let standard: FILE_STANDARD_INFO = info(&handle, FileStandardInfo)?;
    if basic.FileAttributes & UNEXPECTED_ATTRIBUTES != 0
        || standard.Directory != directory
        || standard.DeletePending
        || (!directory && standard.NumberOfLinks != 1)
    {
        return Err(invalid(
            "Reparse Points, Platzhalter und mehrdeutige Dateieinträge sind unzulässig",
        ));
    }
    let id: FILE_ID_INFO = info(&handle, FileIdInfo)?;
    Ok(Entry {
        handle,
        stamp: Stamp {
            identity: Identity {
                volume: id.VolumeSerialNumber,
                file: u128::from_le_bytes(id.FileId.Identifier),
            },
            length: standard.EndOfFile as u64,
            modified: (basic.LastWriteTime, 0),
        },
    })
}

pub(super) fn open_directory(path: &Path) -> io::Result<Entry> {
    // Die Verzeichnisnamen bleiben während des gesamten Exports verankert.
    entry(
        open(
            path,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            OPEN_EXISTING,
            OPEN_ENTRY,
        )?,
        true,
    )
}

pub(super) fn open_regular(path: &Path) -> io::Result<Entry> {
    // Nur Attribute lesen, damit das gehaltene Handle den Medienprozess nicht sperrt.
    let entry = entry(
        open(
            path,
            FILE_READ_ATTRIBUTES,
            SHARE_ALL,
            OPEN_EXISTING,
            OPEN_ENTRY,
        )?,
        false,
    )?;
    let original = wide(path)?;
    let mut long = vec![0; original.len()];
    let count =
        unsafe { GetLongPathNameW(original.as_ptr(), long.as_mut_ptr(), long.len() as u32) };
    if count == 0 {
        return Err(io::Error::last_os_error());
    }
    // Ein 8.3-Alias würde eine andere namensbasierte Reservierung verwenden.
    if count as usize != original.len() - 1
        || String::from_utf16_lossy(&original[..original.len() - 1]).to_lowercase()
            != String::from_utf16_lossy(&long[..count as usize]).to_lowercase()
    {
        return Err(invalid(
            "Das Ausgabeziel muss seinen langen Windows-Dateinamen verwenden",
        ));
    }
    Ok(entry)
}

pub(super) fn validate_volume(handle: &File) -> io::Result<()> {
    let mut name = [0; 32];
    checked(unsafe {
        GetVolumeInformationByHandleW(
            handle.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    })?;
    if name[..5] != [78, 84, 70, 83, 0] {
        return Err(invalid(
            "Sichere Veröffentlichung ist derzeit nur auf lokalem NTFS verfügbar",
        ));
    }
    Ok(())
}

pub(super) fn create_private_directory(path: &Path) -> io::Result<Entry> {
    let path_wide = wide(path)?;
    let sddl: Vec<_> = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)\0"
        .encode_utf16()
        .collect();
    let mut descriptor = null_mut();
    checked(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    })?;
    // Besitzer und SYSTEM erhalten Zugriff. Die ACL des Zielordners wird
    // für den privaten Arbeitsbereich ausdrücklich nicht übernommen.
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let result = checked(unsafe { CreateDirectoryW(path_wide.as_ptr(), &attributes) });
    unsafe { LocalFree(descriptor) };
    result?;
    open_directory(path)
}

pub(super) fn create_output(path: &Path) -> io::Result<Entry> {
    let handle = open(path, GENERIC_WRITE, SHARE_ALL, CREATE_NEW, OPEN_ENTRY)?;
    let owned = entry(handle, false)?;
    let probe = open_regular(path)?;
    if owned.stamp.identity != probe.stamp.identity {
        return Err(conflict("Neu angelegte Staging-Datei wurde ausgetauscht"));
    }
    // Das Schreibhandle schließen, damit FFmpeg die Datei erneut öffnen kann.
    Ok(probe)
}

pub(super) struct Lease {
    _handle: File,
}

fn reserved_name(target: &Path, prefix: &str) -> OsString {
    let mut name = OsString::from(prefix);
    name.push(target.file_name().expect("Dateiname wurde geprüft"));
    name
}

fn uses_shared_reservation(target: &Path) -> bool {
    let name = target.file_name().expect("Dateiname wurde geprüft");
    name.encode_wide().count() + JOURNAL_PREFIX.len() > NTFS_NAME_LIMIT
}

pub(super) fn lease(target: &Path, _: &Entry) -> io::Result<Lease> {
    // Lange Ausgaben verwenden eine gemeinsame Sperre im Zielordner.
    // Ältere Namensvarianten und Journale für kürzere Namen bleiben lesbar.
    let path = if uses_shared_reservation(target) {
        target.with_file_name(".hbk-lease")
    } else {
        target.with_file_name(reserved_name(target, LEASE_PREFIX))
    };
    let handle = open(
        &path,
        GENERIC_WRITE | DELETE,
        0,
        CREATE_NEW,
        OPEN_ENTRY | FILE_ATTRIBUTE_HIDDEN | FILE_FLAG_DELETE_ON_CLOSE,
    )?;
    Ok(Lease { _handle: handle })
}

pub(super) fn work_path(parent: &Path, _: &Path) -> io::Result<PathBuf> {
    Ok(parent.join(format!(".hbk-stage-{}", nonce()?)))
}

fn journal_path(target: &Path) -> PathBuf {
    if uses_shared_reservation(target) {
        target.with_file_name(".hbk-recovery")
    } else {
        target.with_file_name(reserved_name(target, JOURNAL_PREFIX))
    }
}

pub(super) fn check_stage_available(target: &Path) -> io::Result<()> {
    let path = journal_path(target);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(_) => Err(conflict(&format!(
            "Wiederherstellungsnachweis vorhanden: {}",
            path.display()
        ))),
    }
}

pub(super) fn sync_output(path: &Path, expected: &Identity) -> io::Result<()> {
    let entry = entry(
        open(path, GENERIC_WRITE, SHARE_ALL, OPEN_EXISTING, OPEN_ENTRY)?,
        false,
    )?;
    if &entry.stamp.identity != expected {
        return Err(conflict("Staging-Datei wurde ausgetauscht"));
    }
    checked(unsafe { FlushFileBuffers(entry.handle.as_raw_handle()) })
}

// Das Handle bestimmt das Quellobjekt. Der Zielname wird niemals überschrieben.
fn rename(handle: &File, to: &Path) -> io::Result<()> {
    let name = wide(to)?;
    let bytes = (name.len() - 1) * size_of::<u16>();
    let size = (offset_of!(FILE_RENAME_INFO, FileName) + bytes + size_of::<u16>())
        .max(size_of::<FILE_RENAME_INFO>());
    // Der variable Dateiname beginnt innerhalb der Struktur. Der Puffer muss
    // die Ausrichtung von FILE_RENAME_INFO haben.
    let mut buffer = vec![0_usize; size.div_ceil(size_of::<usize>())];
    let pointer = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*pointer).FileNameLength = bytes as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*pointer).FileName).cast(),
            name.len(),
        );
        checked(SetFileInformationByHandle(
            handle.as_raw_handle(),
            FileRenameInfo,
            pointer.cast(),
            size as u32,
        ))
    }
}

fn lock_for_move(path: &Path) -> io::Result<Entry> {
    entry(
        open(
            path,
            DELETE | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ,
            OPEN_EXISTING,
            OPEN_ENTRY,
        )?,
        false,
    )
}

pub(super) fn install_new(from: &Path, to: &Path, expected: &Identity) -> io::Result<()> {
    let staged = lock_for_move(from)?;
    if &staged.stamp.identity != expected {
        return Err(conflict("Staging-Datei wurde ausgetauscht"));
    }
    rename(&staged.handle, to)
}

pub(super) fn backup_path<'a>(backup: &'a Path, _: &Path) -> &'a Path {
    backup
}

pub(super) fn replace(
    from: &Path,
    to: &Path,
    backup: &Path,
    previous: &Stamp,
    expected: &Identity,
    preserve: &mut bool,
) -> io::Result<(Stamp, Option<Identity>)> {
    replace_with(from, to, backup, previous, expected, preserve, || Ok(()))
}

fn replace_with(
    from: &Path,
    to: &Path,
    backup: &Path,
    previous: &Stamp,
    expected: &Identity,
    preserve: &mut bool,
    before_install: impl FnOnce() -> io::Result<()>,
) -> io::Result<(Stamp, Option<Identity>)> {
    *preserve = false;
    let original = lock_for_move(to)?;
    if &original.stamp != previous {
        return Err(conflict("Das bestätigte Ziel hat sich geändert"));
    }
    let staged = lock_for_move(from)?;
    if &staged.stamp.identity != expected {
        return Err(conflict("Staging-Datei wurde ausgetauscht"));
    }
    let work = backup.parent().expect("Sicherung liegt im Arbeitsbereich");
    let journal = write_journal(work, to, previous, &staged.stamp)?;
    *preserve = true;
    if let Err(error) = rename(&original.handle, backup) {
        if finish_replacement(to, Some(&journal)).is_ok() {
            *preserve = false;
        }
        return Err(error);
    }
    // ReplaceFileW kann nicht auf das gehaltene Original-Handle begrenzt
    // werden. Beide Umbenennungen verwenden stattdessen geprüfte Handles.
    if let Err(error) = before_install().and_then(|()| rename(&staged.handle, to)) {
        if rename(&original.handle, to).is_ok() && finish_replacement(to, Some(&journal)).is_ok() {
            *preserve = false;
        }
        return Err(error);
    }
    let saved = info::<FILE_BASIC_INFO>(&original.handle, FileBasicInfo)?;
    let attributes = info::<FILE_STANDARD_INFO>(&original.handle, FileStandardInfo)?;
    let mut displaced = original.stamp;
    displaced.modified = (saved.LastWriteTime, 0);
    displaced.length = attributes.EndOfFile as u64;
    Ok((displaced, Some(journal)))
}

pub(super) fn remove_owned(path: &Path, expected: &Identity, directory: bool) -> io::Result<()> {
    let entry = entry(
        open(
            path,
            DELETE | FILE_READ_ATTRIBUTES,
            SHARE_ALL,
            OPEN_EXISTING,
            OPEN_ENTRY,
        )?,
        directory,
    )?;
    if &entry.stamp.identity != expected {
        return Err(conflict("Fremde Datei bleibt erhalten"));
    }
    mark_for_removal(&entry.handle)
}

pub(super) fn remove_backup(path: &Path, expected: &Stamp) -> io::Result<()> {
    let entry = lock_for_move(path)?;
    if &entry.stamp != expected {
        return Err(conflict("Sicherung hat sich geändert"));
    }
    mark_for_removal(&entry.handle)
}

fn mark_for_removal(handle: &File) -> io::Result<()> {
    // Löscht über das geprüfte Handle und bei Ordnern nur einen leeren Eintrag.
    let disposition = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    checked(unsafe {
        SetFileInformationByHandle(
            handle.as_raw_handle(),
            FileDispositionInfoEx,
            (&disposition as *const FILE_DISPOSITION_INFO_EX).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    })
}

fn encode_stamp(stamp: &Stamp) -> String {
    format!(
        "{} {} {} {}\n",
        stamp.identity.volume, stamp.identity.file, stamp.length, stamp.modified.0,
    )
}

fn decode_stamp(line: &str) -> Option<Stamp> {
    let mut fields = line.split(' ');
    let volume = fields.next()?.parse().ok()?;
    let file = fields.next()?.parse().ok()?;
    let length = fields.next()?.parse().ok()?;
    let modified = fields.next()?.parse().ok()?;
    fields.next().is_none().then_some(Stamp {
        identity: Identity { volume, file },
        length,
        modified: (modified, 0),
    })
}

fn journal_target_key(target: &Path) -> String {
    target
        .file_name()
        .expect("Dateiname wurde geprüft")
        .encode_wide()
        .map(|unit| format!("{unit:04x}"))
        .collect()
}

fn decode_target_key(key: &str) -> Option<OsString> {
    let units = key.as_bytes().chunks_exact(4);
    if !units.remainder().is_empty() || !(1..=NTFS_NAME_LIMIT).contains(&units.len()) {
        return None;
    }
    let units: Vec<_> = units
        .map(|code| u16::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok())
        .collect::<Option<_>>()?;
    Some(OsString::from_wide(&units))
}

fn write_journal(
    work: &Path,
    target: &Path,
    previous: &Stamp,
    staged: &Stamp,
) -> io::Result<Identity> {
    let directory = open_directory(work)?;
    let path = work.join(JOURNAL);
    let mut file = entry(
        open(&path, GENERIC_WRITE, SHARE_ALL, CREATE_NEW, OPEN_ENTRY)?,
        false,
    )?;
    let header = if uses_shared_reservation(target) {
        format!("HBK 3\n{}\n", journal_target_key(target))
    } else {
        "HBK 2\n".to_owned()
    };
    let text = format!(
        "{header}{}\n{} {}\n{}{}",
        work.file_name()
            .expect("Arbeitsordner hat einen Namen")
            .to_string_lossy(),
        directory.stamp.identity.volume,
        directory.stamp.identity.file,
        encode_stamp(previous),
        encode_stamp(staged),
    );
    let identity = file.stamp.identity;
    if let Err(error) = file
        .handle
        .write_all(text.as_bytes())
        .and_then(|()| file.handle.sync_all())
    {
        drop(file.handle);
        let _ = remove_owned(&path, &identity, false);
        return Err(error);
    }
    drop(file.handle);
    // Erst der vollständige, synchronisierte Nachweis erhält den festen Namen,
    // bevor die bestätigte Ausgabedatei überhaupt bewegt werden darf.
    if let Err(error) = install_new(&path, &journal_path(target), &identity) {
        let _ = remove_owned(&path, &identity, false);
        return Err(error);
    }
    Ok(identity)
}

pub(super) fn finish_replacement(target: &Path, journal: Option<&Identity>) -> io::Result<()> {
    let journal = journal.expect("Windows-Ersatz wurde vorab protokolliert");
    remove_owned(&journal_path(target), journal, false)
}

pub(super) fn recover(target: &Path, parents: &[(PathBuf, Identity)]) -> io::Result<()> {
    let path = journal_path(target);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    recover_inner(target, &path, parents).map_err(|error| {
        conflict(&format!(
            "Wiederherstellung anhand {} erforderlich: {error}",
            path.display()
        ))
    })
}

fn recover_inner(target: &Path, path: &Path, parents: &[(PathBuf, Identity)]) -> io::Result<()> {
    // Ein laufender Export hält seine Reservierung und wird nicht angefasst.
    let mut pinned = Vec::new();
    for (path, expected) in parents {
        let handle = open_directory(path)?;
        if &handle.stamp.identity != expected {
            return Err(conflict("Elternpfad des Ausgabeziels hat sich geändert"));
        }
        pinned.push(handle);
    }
    let parent = pinned.last().expect("Ziel hat einen Elternpfad");
    validate_volume(&parent.handle)?;
    let _lease = lease(target, parent)?;
    let journal = entry(
        open(
            path,
            GENERIC_READ,
            FILE_SHARE_READ,
            OPEN_EXISTING,
            OPEN_ENTRY,
        )?,
        false,
    )?;
    let shared = uses_shared_reservation(target);
    let limit = if shared { 2048 } else { 1024 };
    let mut text = String::new();
    (&journal.handle)
        .take(limit as u64 + 1)
        .read_to_string(&mut text)?;
    let mut lines = text.lines();
    if text.len() > limit || lines.next() != Some(if shared { "HBK 3" } else { "HBK 2" }) {
        return Err(conflict("Wiederherstellungsnachweis ist ungültig"));
    }
    if shared {
        let recorded_name = lines
            .next()
            .and_then(decode_target_key)
            .ok_or_else(|| conflict("Dateiname im Wiederherstellungsnachweis ist ungültig"))?;
        if recorded_name.as_os_str() != target.file_name().expect("Dateiname wurde geprüft") {
            return Err(conflict(&format!(
                "Der Wiederherstellungsnachweis gehört zu {recorded_name:?} im selben Ordner"
            )));
        }
    }
    let name = lines
        .next()
        .and_then(|line| {
            line.strip_prefix(".hbk-stage-")
                .filter(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .map(|_| line)
        })
        .ok_or_else(|| conflict("Name des Arbeitsordners fehlt"))?;
    let work = target.with_file_name(name);
    let directory = open_directory(&work)?;
    let folder_id = format!(
        "{} {}",
        directory.stamp.identity.volume, directory.stamp.identity.file
    );
    if lines.next() != Some(&folder_id) {
        return Err(conflict("Wiederherstellungsnachweis ist ungültig"));
    }
    let previous = lines
        .next()
        .and_then(decode_stamp)
        .ok_or_else(|| conflict("Original-ID fehlt"))?;
    let staged = lines
        .next()
        .and_then(decode_stamp)
        .ok_or_else(|| conflict("Staging-ID fehlt"))?;
    if lines.next().is_some() || previous.identity == staged.identity {
        return Err(conflict("Wiederherstellungsnachweis ist mehrdeutig"));
    }

    let backup_path = work.join(BACKUP);
    let staged_path = work.join("ausgabe.m4b");
    let actual = super::inspect_file(target)?.map(|entry| entry.stamp);
    let backup = super::inspect_file(&backup_path)?.map(|entry| entry.stamp);
    let output = super::inspect_file(&staged_path)?.map(|entry| entry.stamp);
    match (actual.as_ref(), backup.as_ref(), output.as_ref()) {
        (None, Some(old), Some(new)) if old == &previous && new == &staged => {
            let original = lock_for_move(&backup_path)?;
            if original.stamp != previous {
                return Err(conflict("Sicherung hat sich geändert"));
            }
            rename(&original.handle, target)?;
            remove_backup(&staged_path, &staged)?;
        }
        (Some(old), None, Some(new)) if old == &previous && new == &staged => {
            remove_backup(&staged_path, &staged)?;
        }
        (Some(new), Some(old), None) if old == &previous && new == &staged => {
            remove_backup(&backup_path, &previous)?;
        }
        (Some(file), None, None) if file == &staged || file == &previous => {}
        _ => {
            return Err(conflict(
                "Vorgefundene Dateien stimmen nicht eindeutig mit dem Nachweis überein",
            ))
        }
    }
    let journal_id = journal.stamp.identity;
    drop(journal.handle);
    finish_replacement(target, Some(&journal_id))?;
    let directory_id = directory.stamp.identity;
    drop(directory.handle);
    remove_owned(&work, &directory_id, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Destination;
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn abandoned_directory_with_no_journal_neither_blocks_nor_gets_removed() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().canonicalize().unwrap().join("Buch.m4b");
        let stage = Destination::snapshot(&target).unwrap().stage().unwrap();
        let abandoned = stage.work.clone();
        let output = stage.path().to_owned();
        fs::write(&output, b"Teil einer frueheren Ausgabe").unwrap();
        // Simuliert, dass der Prozess seine Handles schließt, ohne den
        // Arbeitsordner bei Drop zu bereinigen oder ein Journal anzulegen.
        let mut stage = stage;
        stage.preserve = true;
        drop(stage);

        let next = Destination::snapshot(&target).unwrap().stage().unwrap();
        assert_ne!(next.work, abandoned);
        fs::write(next.path(), b"neue Ausgabe").unwrap();
        next.commit().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"neue Ausgabe");
        assert_eq!(fs::read(&output).unwrap(), b"Teil einer frueheren Ausgabe");
    }

    #[test]
    fn journal_before_backup_restores_normal_operation() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().canonicalize().unwrap().join("Buch.m4b");
        fs::write(&target, b"Original").unwrap();
        let dest = Destination::snapshot(&target).unwrap();
        let mut stage = dest.stage().unwrap();
        fs::write(stage.path(), b"Unfertige Ausgabe").unwrap();
        let work = stage.work.clone();
        let previous = &dest.target.as_ref().unwrap().stamp;
        let staged = open_regular(stage.path()).unwrap().stamp;
        write_journal(&work, &target, previous, &staged).unwrap();
        stage.preserve = true;
        drop(stage);

        assert!(Destination::snapshot(&target).unwrap().exists());
        assert_eq!(fs::read(&target).unwrap(), b"Original");
        assert!(!work.exists());
        assert!(!journal_path(&target).exists());
    }

    #[test]
    fn full_length_target_uses_bounded_journal_and_recovers_its_own_output() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().canonicalize().unwrap();
        let target = parent.join(format!("{}.m4b", "a".repeat(251)));
        let other_target = parent.join(format!("{}.m4b", "b".repeat(251)));
        fs::write(&target, b"Original").unwrap();
        let dest = Destination::snapshot(&target).unwrap();
        let mut stage = dest.stage().unwrap();
        assert!(Destination::snapshot(&other_target)
            .unwrap()
            .stage()
            .is_err());
        fs::write(stage.path(), b"Unfertige Ausgabe").unwrap();
        let work = stage.work.clone();
        let previous = &dest.target.as_ref().unwrap().stamp;
        let staged = open_regular(stage.path()).unwrap().stamp;
        write_journal(&work, &target, previous, &staged).unwrap();
        stage.preserve = true;
        drop(stage);

        assert!(Destination::snapshot(&other_target)
            .unwrap_err()
            .contains("Der Wiederherstellungsnachweis gehört zu"));
        assert!(Destination::snapshot(&target).unwrap().exists());
        assert_eq!(fs::read(&target).unwrap(), b"Original");
        assert!(!work.exists());
        assert!(!journal_path(&target).exists());

        let stage = Destination::snapshot(&target).unwrap().stage().unwrap();
        fs::write(stage.path(), b"fertige Ausgabe").unwrap();
        stage.commit().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"fertige Ausgabe");
    }

    #[test]
    fn keeps_both_files_when_foreign_target_appears_during_publish() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().canonicalize().unwrap().join("Buch.m4b");
        fs::write(&target, b"bereits vorhandene Ausgabe").unwrap();
        let destination = Destination::snapshot(&target).unwrap();
        let mut stage = destination.stage().unwrap();
        fs::write(stage.path(), b"neue Ausgabe").unwrap();

        let work = stage.work.clone();
        let staged = stage.path().to_owned();
        let backup = work.join(BACKUP);
        let previous = &destination.target.as_ref().unwrap().stamp;
        let expected = stage.entry.as_ref().unwrap().stamp.identity.clone();
        let result = replace_with(
            &staged,
            &target,
            &backup,
            previous,
            &expected,
            &mut stage.preserve,
            || fs::write(&target, b"fremde zwischenzeitliche Ausgabe"),
        );
        assert!(result.is_err());
        assert!(stage.preserve);
        drop(stage);

        assert_eq!(
            fs::read(&target).unwrap(),
            b"fremde zwischenzeitliche Ausgabe"
        );
        assert_eq!(fs::read(&backup).unwrap(), b"bereits vorhandene Ausgabe");
        assert_eq!(fs::read(&staged).unwrap(), b"neue Ausgabe");
        let message = Destination::snapshot(&target).unwrap_err();
        assert!(
            message.contains(&journal_path(&target).to_string_lossy().to_string()),
            "{message}"
        );

        // Erst wenn der Konflikt entfernt ist, darf das Programm das Original
        // anhand des Nachweises exklusiv zurückstellen.
        fs::remove_file(&target).unwrap();
        assert!(Destination::snapshot(&target).unwrap().exists());
        assert_eq!(fs::read(&target).unwrap(), b"bereits vorhandene Ausgabe");
        assert!(!work.exists());
    }

    #[test]
    fn reader_without_delete_sharing_keeps_confirmed_file() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().canonicalize().unwrap().join("Buch.m4b");
        fs::write(&target, b"Original").unwrap();
        let stage = Destination::snapshot(&target).unwrap().stage().unwrap();
        fs::write(stage.path(), b"neue Ausgabe").unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&target)
            .unwrap();

        assert!(stage.commit().is_err());
        drop(lock);
        assert_eq!(fs::read(&target).unwrap(), b"Original");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }
}
