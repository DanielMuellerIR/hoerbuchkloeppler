use crate::{checked_version, open_lock, required_files, Config, RunGuard, CLI, GUI};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::{NamedTempFile, TempDir};

const POINTER: &str = "active.json";
const INVENTORY: &str = "installed-files.json";
const STARTER_FILES: &[&str] = &[GUI, CLI, crate::MAINTENANCE, "Uninstall.exe"];
const MAX_FILES: usize = 256;
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pointer {
    pub active: String,
    pub previous: Option<String>,
}

pub fn read_pointer(root: &Path) -> Result<Pointer, String> {
    let path = root.join(POINTER);
    if !plain_file(&path) {
        return Err("Aktiver Installationsverweis fehlt oder ist umgeleitet.".into());
    }
    let file = File::open(path).map_err(io_message)?;
    let value: Pointer =
        serde_json::from_reader(file.take(1024)).map_err(|error| error.to_string())?;
    let active = checked_version(&value.active)?;
    if let Some(previous) = &value.previous {
        if checked_version(previous)? >= active {
            return Err("Ungültige Vorversion im Installationsverweis.".into());
        }
    }
    Ok(value)
}

fn set_pointer(root: &Path, pointer: &Pointer) -> Result<(), String> {
    let mut temporary = NamedTempFile::new_in(root).map_err(io_message)?;
    serde_json::to_writer(temporary.as_file_mut(), pointer).map_err(|error| error.to_string())?;
    temporary.as_file().sync_all().map_err(io_message)?;
    // Die neue Datei liegt auf demselben Volume und ersetzt den Verweis in einem Schritt.
    temporary
        .persist(root.join(POINTER))
        .map_err(|error| io_message(error.error))?;
    Ok(())
}

pub fn exclusive(root: &Path, wait: Duration) -> Result<File, String> {
    let lock = open_lock(root)?;
    let start = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::WouldBlock) if start.elapsed() < wait => {
                thread::sleep(Duration::from_millis(100));
            }
            Err(TryLockError::WouldBlock) => {
                return Err("Hörbuchklöppler oder die CLI wird noch verwendet.".into());
            }
            Err(TryLockError::Error(error)) => return Err(io_message(error)),
        }
    }
}

pub fn bootstrap(root: &Path, archive: &Path, version: &str) -> Result<(), String> {
    checked_version(version)?;
    let _lock = exclusive(root, Duration::ZERO)?;
    match fs::symlink_metadata(root.join(POINTER)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => return Err("Die Benutzerinstallation ist bereits vorhanden.".into()),
    }
    let inventory = hashes(root, STARTER_FILES.iter().copied())
        .map_err(|error| format!("Starter lesen: {error}"))?;
    write_inventory(root, &inventory).map_err(|error| format!("Starter erfassen: {error}"))?;
    let result = stage_and_switch(
        root,
        File::open(archive).map_err(io_message)?,
        version,
        None,
    );
    if result.is_err() {
        let _ = fs::remove_file(root.join(INVENTORY));
    }
    result
}

pub fn apply(
    root: &Path,
    config: &Config,
    current: &str,
    expected: &str,
    identity: &str,
    wait: Duration,
) -> Result<(), String> {
    if read_pointer(root)?.active != current {
        return Err("Die Installation hat sich seit der Updateprüfung geändert.".into());
    }
    let offer = config
        .check(current)?
        .ok_or("Das bestätigte Update ist nicht mehr verfügbar.")?;
    if offer.version() != expected || offer.identity() != identity {
        return Err("Der angebotene Versionsstand hat sich geändert.".into());
    }
    let mut package = NamedTempFile::new_in(root).map_err(io_message)?;
    config.download(&offer, package.as_file_mut())?;
    package.as_file().sync_all().map_err(io_message)?;
    config.verify_package(&offer, package.reopen().map_err(io_message)?)?;

    let _lock = exclusive(root, wait)?;
    if read_pointer(root)?.active != current {
        return Err("Die Installation hat sich während des Downloads geändert.".into());
    }
    stage_and_switch(
        root,
        package.reopen().map_err(io_message)?,
        expected,
        Some(current),
    )
}

fn stage_and_switch(
    root: &Path,
    archive: File,
    version: &str,
    previous: Option<&str>,
) -> Result<(), String> {
    stage_and_verify(root, archive, version, previous, health)
}

// Windows kann unmittelbar nach dem Ende der Laufzeitprüfung noch kurz
// offene Handles im Versionsordner haben. Den Zeiger erst danach ändern.
fn move_version(source: &Path, target: &Path) -> io::Result<()> {
    let start = Instant::now();
    loop {
        match fs::symlink_metadata(target) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
            Ok(_) => return Err(io::Error::from(io::ErrorKind::AlreadyExists)),
        }
        match fs::rename(source, target) {
            Err(error)
                if cfg!(windows)
                    && matches!(error.raw_os_error(), Some(5 | 32 | 33))
                    && start.elapsed() < Duration::from_secs(3) =>
            {
                thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

fn stage_and_verify(
    root: &Path,
    archive: File,
    version: &str,
    previous: Option<&str>,
    check: impl FnOnce(&Path, &str) -> Result<(), String>,
) -> Result<(), String> {
    let versions = root.join("versions");
    fs::create_dir_all(&versions).map_err(io_message)?;
    if !plain_dir(&versions) {
        return Err("Der Versionsordner ist umgeleitet.".into());
    }
    let final_dir = versions.join(version);
    match fs::symlink_metadata(&final_dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => return Err("Versionsordner ist bereits vorhanden.".into()),
    }
    let stage = TempDir::new_in(&versions).map_err(io_message)?;
    let inventory =
        unpack(archive, stage.path()).map_err(|error| format!("Paket entpacken: {error}"))?;
    write_inventory(stage.path(), &inventory)
        .map_err(|error| format!("Paket erfassen: {error}"))?;
    check(stage.path(), version).map_err(|error| format!("Version {version} prüfen: {error}"))?;
    move_version(stage.path(), &final_dir)
        .map_err(|error| format!("Versionsordner {version} übernehmen: {error}"))?;
    if let Err(error) = set_pointer(
        root,
        &Pointer {
            active: version.into(),
            previous: previous.map(String::from),
        },
    ) {
        // Beim Zurückschieben unter den eigenen Staging-Namen wird auch bei
        // vollem Volume kein zusätzlicher Quarantäneordner benötigt.
        if !matches!(
            fs::symlink_metadata(stage.path()),
            Err(ref error) if error.kind() == io::ErrorKind::NotFound
        ) {
            let _ = stage.keep();
            return Err(format!(
                "{error}. Staging-Name ist belegt, Versionsordner blieb erhalten."
            ));
        }
        if let Err(cleanup) = move_version(&final_dir, stage.path()) {
            let _ = stage.keep();
            return Err(format!("{error}. Versionsordner blieb erhalten: {cleanup}"));
        }
        return Err(error);
    }
    // Der frühere Staging-Name gehört nach der Umbenennung nicht mehr uns.
    let _ = stage.keep();
    Ok(())
}

fn unpack(archive: File, stage: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut archive = zip::ZipArchive::new(archive).map_err(|error| error.to_string())?;
    if archive.len() > MAX_FILES {
        return Err("Updatepaket enthält zu viele Dateien.".into());
    }
    let mut remaining = MAX_UNPACKED;
    let mut files = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|error| error.to_string())?;
        let name = entry.name();
        if !allowed_name(name) || !entry.is_file() || entry.is_symlink() || entry.size() > remaining
        {
            return Err("Unzulässiger Archiveintrag.".into());
        }
        files.push(name.to_owned());
        let target = stage.join(name);
        fs::create_dir_all(target.parent().ok_or("Zielordner fehlt.")?).map_err(io_message)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)
            .map_err(io_message)?;
        let size = entry.size();
        if io::copy(&mut entry.take(size + 1), &mut output).map_err(io_message)? != size {
            return Err("Archivgröße stimmt nicht.".into());
        }
        output.sync_all().map_err(io_message)?;
        remaining -= size;
    }
    for required in required_files() {
        if !stage.join(&required).is_file() {
            return Err(format!("{required} fehlt im Updatepaket."));
        }
    }
    hashes(stage, files.iter().map(String::as_str))
}

fn allowed_name(name: &str) -> bool {
    if ["WebView2Loader.dll", "libunwind.dll"].contains(&name)
        || required_files().any(|required| required == name)
    {
        return true;
    }
    // Lizenzhinweise bleiben in einem festen Unterordner.
    let Some((folder, file)) = name.split_once('/') else {
        return false;
    };
    let Some((stem, ext)) = file.rsplit_once('.') else {
        return false;
    };
    let upper = stem.to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit());
    !reserved
        && !stem.is_empty()
        && file.len() <= 100
        && stem
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && (folder, ext) == ("licenses", "txt")
}

fn health(directory: &Path, version: &str) -> Result<(), String> {
    for name in [GUI, CLI] {
        let output = tempfile::tempfile_in(directory.parent().ok_or("Versionsordner fehlt.")?)
            .map_err(io_message)?;
        let mut command = Command::new(directory.join(name));
        crate::background(&mut command);
        let mut child = command
            .arg("--hbk-install-health")
            .current_dir(directory)
            .stdin(Stdio::null())
            .stdout(Stdio::from(output.try_clone().map_err(io_message)?))
            .stderr(Stdio::null())
            .spawn()
            .map_err(io_message)?;
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().map_err(io_message)? {
                break status;
            }
            if start.elapsed() >= Duration::from_secs(20) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "Laufzeitprüfung für {name} hat das Zeitlimit erreicht."
                ));
            }
            thread::sleep(Duration::from_millis(50));
        };
        use std::io::{Seek, SeekFrom};
        let mut output = output;
        output.seek(SeekFrom::Start(0)).map_err(io_message)?;
        let mut result = String::new();
        output
            .take(256)
            .read_to_string(&mut result)
            .map_err(io_message)?;
        if !status.success()
            || result.trim_end_matches(['\r', '\n']) != format!("HBK-HEALTH {version}")
        {
            return Err(format!("Laufzeitprüfung für {name} fehlgeschlagen."));
        }
    }
    Ok(())
}

pub fn launch(root: &Path, program: &str, args: &[OsString]) -> Result<i32, String> {
    validate_program(program)?;
    let guard = RunGuard::shared(root)?;
    let pointer = read_pointer(root)?;
    let failure = match start_checked(root, &pointer.active, program, args) {
        Ok(child) => return exit_code(child),
        Err(error) => error,
    };
    drop(guard);
    let Some(previous) = pointer.previous else {
        return Err(failure);
    };
    let warning = {
        let _lock = exclusive(root, Duration::ZERO)?;
        if read_pointer(root)?.active != pointer.active {
            return Err("Der aktive Stand wurde zwischenzeitlich geändert.".into());
        }
        health(&root.join("versions").join(&previous), &previous)?;
        rollback(root, &pointer.active, &previous)?
    };
    let _guard = RunGuard::shared(root)?;
    let active = read_pointer(root)?.active;
    let child = start_checked(root, &active, program, args)?;
    if let Some(message) = warning {
        if program == GUI {
            crate::show_error(&message);
        } else {
            eprintln!("{message}");
        }
    }
    exit_code(child)
}

fn rollback(root: &Path, failed: &str, previous: &str) -> Result<Option<String>, String> {
    // Erst den geprüften Stand aktivieren. Auch bei einem Prozessabbruch
    // während der Quarantäne bleibt der Verweis auf eine vorhandene Version gerichtet.
    set_pointer(
        root,
        &Pointer {
            active: previous.into(),
            previous: None,
        },
    )?;
    // Ein gesperrter Diagnoseordner darf den eigentlichen Start mit den
    // ursprünglichen Argumenten nach erfolgreicher Umschaltung nicht verhindern.
    Ok(quarantine_version(root, failed).err().map(|error| {
        format!(
            "Vorversion ist aktiv. Fehlgestartetes Paket konnte nicht verschoben werden: {error}"
        )
    }))
}

fn quarantine_version(root: &Path, failed: &str) -> Result<(), String> {
    let versions = root.join("versions");
    if matches!(fs::symlink_metadata(versions.join(failed)), Err(e) if e.kind() == io::ErrorKind::NotFound)
    {
        return Ok(());
    }
    // Diagnose neben der Installation aufbewahren. Sie darf weder bei
    // der Deinstallation verloren gehen noch das nächste Setup blockieren.
    let quarantine = tempfile::Builder::new()
        .prefix("Hoerbuchkloeppler-fehlstart-")
        .tempdir_in(
            root.parent()
                .ok_or("Installationsordner ohne übergeordneten Ordner.")?,
        )
        .map_err(io_message)?;
    move_version(&versions.join(failed), &quarantine.path().join(failed)).map_err(io_message)?;
    let _ = quarantine.keep();
    Ok(())
}

fn validate_program(program: &str) -> Result<(), String> {
    if ![GUI, CLI].contains(&program) {
        return Err("Unbekanntes Startprogramm.".into());
    }
    Ok(())
}

// Das Versionsinventar dient als unabhängige CLI-Anzeige. Die gemeinsame
// Laufzeitsperre schützt weiterhin den tatsächlichen Installationswechsel.
pub(crate) fn hold_cli(version_dir: &Path) -> Result<File, String> {
    let file = File::open(version_dir.join(INVENTORY)).map_err(io_message)?;
    file.try_lock_shared().map_err(|e| e.to_string())?;
    Ok(file)
}

pub(crate) fn check_cli_idle(version_dir: &Path) -> Result<(), String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(version_dir.join(INVENTORY))
        .map_err(io_message)?;
    file.try_lock()
        .map_err(|_| "Bitte zuerst die laufende CLI beenden.".to_string())
}

// Die zweite Tauri-Instanz beendet sich nach Übergabe der Argumente an
// die laufende Instanz. Nur deren tatsächlich gemeldete Bereitschaft zählt.
fn gui_running(root: &Path) -> bool {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .write(true)
        .open(root.join(INVENTORY))
    else {
        return false;
    };
    matches!(file.try_lock(), Err(TryLockError::WouldBlock))
}

pub(crate) fn hold_gui_ready(root: &Path) -> Result<(), String> {
    static RUNNING: std::sync::OnceLock<File> = std::sync::OnceLock::new();
    let file = File::open(root.join(INVENTORY)).map_err(io_message)?;
    file.try_lock_shared().map_err(|e| e.to_string())?;
    let _ = RUNNING.set(file);
    Ok(())
}

fn start_checked(
    root: &Path,
    version: &str,
    program: &str,
    args: &[OsString],
) -> Result<Child, String> {
    if program == CLI
        || args
            .first()
            .is_some_and(|a| a == "--hbk-install-health" || a == "--version")
    {
        return spawn_program(root, version, program, args, None).map_err(io_message);
    }
    let handshake = TempDir::new().map_err(io_message)?;
    let ready = handshake.path().join("gui-ready");
    let mut child =
        spawn_program(root, version, program, args, Some(&ready)).map_err(io_message)?;
    let start = Instant::now();
    loop {
        if plain_file(&ready) {
            return Ok(child);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if plain_file(&ready) {
                    return Ok(child);
                }
                // Eine Weiterleitung kann vor dem ersten getState eintreffen.
                // Erst das Signal der anderen Instanz bestätigt den Start.
                while status.success() && start.elapsed() < Duration::from_secs(30) {
                    if gui_running(root) {
                        return Ok(child);
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                return Err(format!(
                    "Programmstart vor GUI-Bereitschaft beendet: {status}"
                ));
            }
            Ok(None) if start.elapsed() < Duration::from_secs(30) => {}
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(result.err().map(io_message).unwrap_or_else(|| {
                    "Die GUI hat ihre Bereitschaft nicht innerhalb von 30 Sekunden gemeldet.".into()
                }));
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn spawn_program(
    root: &Path,
    version: &str,
    program: &str,
    args: &[OsString],
    ready: Option<&Path>,
) -> io::Result<Child> {
    let versions = root.join("versions");
    let directory = versions.join(version);
    let exe = directory.join(program);
    if !plain_dir(&versions) || !plain_dir(&directory) || !plain_file(&exe) {
        return Err(io::Error::other(
            "Programmdatei fehlt oder wurde umgeleitet.",
        ));
    }
    let mut command = Command::new(exe);
    command.args(args).env_remove(crate::GUI_READY_FILE);
    if let Some(ready) = ready {
        command.env(crate::GUI_READY_FILE, ready);
    }
    command.spawn()
}

fn exit_code(mut child: Child) -> Result<i32, String> {
    child
        .wait()
        .map(|status: ExitStatus| status.code().unwrap_or(1))
        .map_err(io_message)
}

fn io_message(error: io::Error) -> String {
    error.to_string()
}

fn file_hash(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(io_message)?;
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).map_err(io_message)?;
    Ok(format!("{:x}", hash.finalize()))
}

pub(crate) fn is_installation(root: &Path) -> bool {
    read_inventory(root).is_ok_and(|files| starter_inventory(&files))
}

fn starter_inventory(files: &BTreeMap<String, String>) -> bool {
    files.len() == STARTER_FILES.len() && STARTER_FILES.iter().all(|name| files.contains_key(*name))
}

fn hashes<'a>(
    directory: &Path,
    names: impl Iterator<Item = &'a str>,
) -> Result<BTreeMap<String, String>, String> {
    names
        .map(|name| Ok((name.into(), file_hash(&directory.join(name))?)))
        .collect()
}

fn write_inventory(directory: &Path, files: &BTreeMap<String, String>) -> Result<(), String> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(directory.join(INVENTORY))
        .map_err(io_message)?;
    serde_json::to_writer(&file, files).map_err(|error| error.to_string())?;
    file.sync_all().map_err(io_message)
}

fn read_inventory(directory: &Path) -> Result<BTreeMap<String, String>, String> {
    let path = directory.join(INVENTORY);
    if !plain_file(&path) {
        return Err("Installationsverzeichnis besitzt keine Dateiliste.".into());
    }
    let file = File::open(path).map_err(io_message)?;
    serde_json::from_reader(file.take(128 * 1024)).map_err(|error| error.to_string())
}

fn plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir() && !redirected(&metadata))
}

fn plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file() && !redirected(&metadata))
}

fn redirected(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Auch Windows-Junctions und andere Reparse Points ablehnen.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

/// Ruft nach erfolgreicher Dateiprüfung die benutzerspezifische PATH-Bereinigung
/// auf. Die laufende NSIS-Deinstallation entfernt anschließend die Starter.
pub fn uninstall(
    root: &Path,
    clean_user_path: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let _lock = exclusive(root, Duration::ZERO)?;
    let _ = read_pointer(root)?;
    let expected = read_inventory(root)?;
    if !starter_inventory(&expected)
        || expected.keys().any(|name| !plain_file(&root.join(name)))
        || expected != hashes(root, STARTER_FILES.iter().copied())?
    {
        return Err("Installationsstarter wurden verändert und bleiben erhalten.".into());
    }
    clean_user_path()?;
    fs::remove_file(root.join(POINTER)).map_err(io_message)?;

    let versions = root.join("versions");
    if plain_dir(&versions) {
        if let Ok(entries) = fs::read_dir(&versions) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name
                    .to_str()
                    .is_some_and(|name| checked_version(name).is_ok())
                    && plain_dir(&entry.path())
                {
                    remove_payload(&entry.path());
                }
            }
        }
        let _ = fs::remove_dir(&versions);
    }
    let _ = fs::remove_file(root.join(INVENTORY));
    Ok(())
}

fn remove_payload(directory: &Path) {
    let Ok(inventory) = read_inventory(directory) else {
        return;
    };
    for (name, expected) in inventory {
        if !allowed_name(&name) {
            continue;
        }
        let path = directory.join(name);
        if path.parent().is_some_and(plain_dir)
            && plain_file(&path)
            && file_hash(&path).is_ok_and(|actual| actual == expected)
        {
            let _ = fs::remove_file(path);
        }
    }
    let _ = fs::remove_file(directory.join(INVENTORY));
    for subdir in ["tools", "licenses"] {
        let _ = fs::remove_dir(directory.join(subdir));
    }
    let _ = fs::remove_dir(directory);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};
    use zip::write::SimpleFileOptions;

    #[cfg(windows)]
    #[test]
    fn version_move_waits_for_a_short_directory_lock() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = TempDir::new().unwrap();
        let source = root.path().join("stage");
        let target = root.path().join("1.0.0");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("test"), b"fertig").unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(3)
            .custom_flags(0x02000000) // FILE_FLAG_BACKUP_SEMANTICS für Verzeichnisse
            .open(&source)
            .unwrap();
        assert!(fs::rename(&source, &target).is_err());
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(250));
            drop(lock);
        });
        move_version(&source, &target).unwrap();
        release.join().unwrap();
        assert_eq!(fs::read(target.join("test")).unwrap(), b"fertig");
        fs::create_dir(&source).unwrap();
        assert_eq!(
            move_version(&source, &target).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
    }

    fn package(root: &Path, extra: Option<&str>) -> File {
        let file = tempfile::tempfile_in(root).unwrap();
        let mut archive = zip::ZipWriter::new(file);
        for name in required_files().chain(extra.map(String::from)) {
            archive
                .start_file(&name, SimpleFileOptions::default())
                .unwrap();
            archive.write_all(name.as_bytes()).unwrap();
        }
        let mut file = archive.finish().unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file
    }

    fn set_a(root: &Path) {
        set_pointer(
            root,
            &Pointer {
                active: "0.0.1".into(),
                previous: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn rollback_accepts_missing_active_directory() {
        let root = TempDir::new().unwrap();
        fs::create_dir_all(root.path().join("versions/0.0.1")).unwrap();
        rollback(root.path(), "0.0.2", "0.0.1").unwrap();
        assert_eq!(read_pointer(root.path()).unwrap().active, "0.0.1");
    }

    #[test]
    #[cfg(windows)]
    fn rollback_keeps_working_when_failed_version_is_locked() {
        use std::os::windows::fs::OpenOptionsExt;
        let parent = TempDir::new().unwrap();
        let root = TempDir::new_in(parent.path()).unwrap();
        let versions = root.path().join("versions");
        fs::create_dir_all(versions.join("0.0.1")).unwrap();
        let failed = versions.join("0.0.2");
        fs::create_dir(&failed).unwrap();
        // FILE_FLAG_BACKUP_SEMANTICS erlaubt ein Handle auf den Ordner selbst.
        let _lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .custom_flags(0x02000000)
            .open(&failed)
            .unwrap();
        let warning = rollback(root.path(), "0.0.2", "0.0.1").unwrap();
        assert!(warning.is_some());
        assert_eq!(read_pointer(root.path()).unwrap().active, "0.0.1");
    }

    #[test]
    fn rollback_releases_version_name_for_another_attempt() {
        let parent = TempDir::new().unwrap();
        let root = TempDir::new_in(parent.path()).unwrap();
        let versions = root.path().join("versions");
        fs::create_dir_all(versions.join("0.0.1")).unwrap();
        fs::create_dir(versions.join("0.0.2")).unwrap();
        fs::write(
            versions.join("0.0.2").join("diagnose"),
            b"vorheriger Versuch",
        )
        .unwrap();
        set_pointer(
            root.path(),
            &Pointer {
                active: "0.0.2".into(),
                previous: Some("0.0.1".into()),
            },
        )
        .unwrap();
        rollback(root.path(), "0.0.2", "0.0.1").unwrap();
        assert_eq!(read_pointer(root.path()).unwrap().active, "0.0.1");
        fs::create_dir(versions.join("0.0.2")).unwrap();
        let kept = fs::read_dir(parent.path())
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("Hoerbuchkloeppler-fehlstart-")
            })
            .unwrap();
        assert_eq!(
            fs::read(kept.path().join("0.0.2").join("diagnose")).unwrap(),
            b"vorheriger Versuch"
        );
    }

    #[test]
    fn portable_version_directory_is_not_an_installation() {
        let root = TempDir::new().unwrap();
        let portable = root.path().join("versions").join("0.0.1").join(GUI);
        assert!(crate::installed_location(&portable).is_none());
    }

    #[test]
    fn run_guards_block_installation_and_exclusive_guard_blocks_new_starts() {
        let root = TempDir::new().unwrap();
        let active = RunGuard::shared(root.path()).unwrap();
        let second = RunGuard::shared(root.path()).unwrap();
        assert!(exclusive(root.path(), Duration::ZERO).is_err());
        drop((active, second));
        let update = exclusive(root.path(), Duration::ZERO).unwrap();
        assert!(RunGuard::shared(root.path()).is_err());
        drop(update);
        assert!(RunGuard::shared(root.path()).is_ok());
    }

    #[test]
    fn stages_complete_candidate_before_switching_both_launchers() {
        let root = TempDir::new().unwrap();
        set_a(root.path());
        stage_and_verify(
            root.path(),
            package(root.path(), None),
            "0.0.2",
            Some("0.0.1"),
            |stage, version| {
                assert_eq!(version, "0.0.2");
                assert_eq!(read_pointer(root.path()).unwrap().active, "0.0.1");
                assert_eq!(fs::read_to_string(stage.join(GUI)).unwrap(), GUI);
                assert_eq!(fs::read_to_string(stage.join(CLI)).unwrap(), CLI);
                Ok(())
            },
        )
        .unwrap();
        let pointer = read_pointer(root.path()).unwrap();
        assert_eq!(pointer.active, "0.0.2");
        assert_eq!(pointer.previous.as_deref(), Some("0.0.1"));
    }

    #[test]
    fn failed_health_or_bad_archive_leaves_old_version_and_cleans_stage() {
        let root = TempDir::new().unwrap();
        set_a(root.path());
        assert!(stage_and_verify(
            root.path(),
            package(root.path(), None),
            "0.0.2",
            Some("0.0.1"),
            |_, _| Err("Defekte Laufzeit".into())
        )
        .is_err());
        for name in ["../outside", "tools/con.txt", "licenses/README.txt:extra"] {
            assert!(stage_and_verify(
                root.path(),
                package(root.path(), Some(name)),
                "0.0.2",
                Some("0.0.1"),
                |_, _| panic!("unzulässiges Archiv übernommen")
            )
            .is_err());
        }
        assert_eq!(read_pointer(root.path()).unwrap().active, "0.0.1");
        assert_eq!(
            fs::read_dir(root.path().join("versions")).unwrap().count(),
            0
        );
        assert!(!root.path().join("outside").exists());
    }

    #[test]
    fn failed_pointer_commit_keeps_existing_path_and_removes_candidate() {
        let root = TempDir::new().unwrap();
        let pointer = root.path().join(POINTER);
        fs::create_dir(&pointer).unwrap();
        let foreign = pointer.join("keep.txt");
        fs::write(&foreign, "keep").unwrap();
        assert!(stage_and_verify(
            root.path(),
            package(root.path(), None),
            "0.0.2",
            Some("0.0.1"),
            |_, _| Ok(())
        )
        .is_err());
        assert_eq!(fs::read_to_string(foreign).unwrap(), "keep");
        assert_eq!(
            fs::read_dir(root.path().join("versions")).unwrap().count(),
            0
        );
    }

    #[test]
    fn uninstall_keeps_modified_and_foreign_files() {
        let root = TempDir::new().unwrap();
        let dir = root.path();
        for name in STARTER_FILES {
            fs::write(dir.join(name), name).unwrap();
        }
        write_inventory(dir, &hashes(dir, STARTER_FILES.iter().copied()).unwrap()).unwrap();
        set_a(dir);
        stage_and_verify(dir, package(dir, None), "0.0.2", Some("0.0.1"), |_, _| {
            Ok(())
        })
        .unwrap();
        let version = dir.join("versions/0.0.2");
        fs::write(version.join(CLI), "modified").unwrap();
        fs::write(version.join("notes.txt"), "keep").unwrap();
        fs::write(dir.join("Projekt.hkproject"), "keep").unwrap();
        uninstall(dir, || Ok(())).unwrap();
        assert!(!version.join(GUI).exists());
        assert_eq!(fs::read_to_string(version.join(CLI)).unwrap(), "modified");
        assert!(version.join("notes.txt").exists());
        assert!(dir.join("Projekt.hkproject").exists());
    }

    #[cfg(unix)]
    #[test]
    fn failed_gui_start_restores_both_launch_paths() {
        use std::os::unix::fs::PermissionsExt;
        let root = TempDir::new().unwrap();
        for version in ["0.0.1", "0.0.2"] {
            let directory = root.path().join("versions").join(version);
            fs::create_dir_all(&directory).unwrap();
            for name in [GUI, CLI] {
                let script = if version == "0.0.1" {
                    "#!/bin/sh\nif [ \"$1\" = --hbk-install-health ]; then echo HBK-HEALTH 0.0.1; elif [ -n \"$HBK_GUI_READY_FILE\" ]; then : > \"$HBK_GUI_READY_FILE\"; fi\nexit 0\n"
                } else {
                    "#!/bin/sh\nexit 0\n"
                };
                let executable = directory.join(name);
                fs::write(&executable, script).unwrap();
                fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        set_pointer(
            root.path(),
            &Pointer {
                active: "0.0.2".into(),
                previous: Some("0.0.1".into()),
            },
        )
        .unwrap();
        assert_eq!(launch(root.path(), GUI, &[]).unwrap(), 0);
        assert_eq!(read_pointer(root.path()).unwrap().active, "0.0.1");
        assert_eq!(launch(root.path(), CLI, &[]).unwrap(), 0);
    }
}

#[cfg(test)]
#[test]
fn cli_prevents_handoff_before_gui_exit() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(INVENTORY), b"{}").unwrap();
    check_cli_idle(dir.path()).unwrap();
    let running = hold_cli(dir.path()).unwrap();
    assert!(check_cli_idle(dir.path()).is_err());
    drop(running);
    check_cli_idle(dir.path()).unwrap();
}
