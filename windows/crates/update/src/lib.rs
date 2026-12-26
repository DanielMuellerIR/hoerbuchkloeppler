use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

mod feed;
pub mod install;

pub use feed::{Config, Offer};

pub const PRODUCT_VERSION: &str = include_str!("../../../../VERSION");
pub const GUI: &str = "Hoerbuchkloeppler.exe";
pub const CLI: &str = "kloeppler.exe";
pub const MAINTENANCE: &str = "hbk-maintenance.exe";
const TOOL_FILES: &str = include_str!("../../../packaging/tool-files.txt");

fn required_files() -> impl Iterator<Item = String> {
    [GUI.to_owned(), CLI.to_owned()]
        .into_iter()
        .chain(TOOL_FILES.lines().map(|name| format!("tools/{name}")))
}

/// Sperre vom Einstieg bis zum Ende des Programms halten, auch bei direktem Start
/// der EXE. Die Laufzeitprobe des Installers wird vor dieser Prüfung behandelt.
pub struct RunGuard {
    _lock: File,
    cli: Option<File>,
}

impl RunGuard {
    pub fn for_current_exe() -> Result<Option<Self>, String> {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let Some((root, version)) = installed_location(&exe) else {
            return Ok(None);
        };
        let mut guard = Self::shared(root)?;
        if exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case(CLI)) {
            guard.cli = Some(install::hold_cli(
                exe.parent().ok_or("Programmordner fehlt.")?,
            )?);
        }
        if install::read_pointer(root)?.active != version {
            return Err(
                "Diese Programmversion ist nicht aktiv. Bitte den Starter verwenden.".into(),
            );
        }
        Ok(Some(guard))
    }

    pub fn shared(root: &Path) -> Result<Self, String> {
        let lock = open_lock(root)?;
        lock.try_lock_shared()
            .map_err(|error| format!("Programmstart während der Installation gesperrt: {error}"))?;
        Ok(Self {
            _lock: lock,
            cli: None,
        })
    }
}

fn open_lock(root: &Path) -> Result<File, String> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("use.lock"))
        .map_err(|error| error.to_string())
}

pub fn runs_from_installation() -> bool {
    std::env::current_exe().is_ok_and(|exe| installed_location(&exe).is_some())
}

fn installed_location(exe: &Path) -> Option<(&Path, &str)> {
    let dir = exe.parent()?;
    let versions = dir.parent()?;
    if versions.file_name()?.to_str()? != "versions" {
        return None;
    }
    let root = versions.parent()?;
    let version = dir.file_name()?.to_str()?;
    checked_version(version).ok()?;
    install::is_installation(root).then_some((root, version))
}

fn checked_version(value: &str) -> Result<semver::Version, String> {
    let version = semver::Version::parse(value).map_err(|error| error.to_string())?;
    if !version.build.is_empty() || !version.pre.is_empty() || value.len() > 35 {
        return Err("Ungültige Produktversion.".into());
    }
    Ok(version)
}

pub fn current_directory() -> Result<PathBuf, String> {
    std::env::current_exe()
        .map_err(|error| error.to_string())?
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Programmordner fehlt.".into())
}

fn background(_command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Für Hilfsprozesse keinen zusätzlichen Konsolen-Tab öffnen.
        _command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
}

pub fn show_error(error: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let text: Vec<_> = error.encode_utf16().chain([0]).collect();
        let title: Vec<_> = "Hörbuchklöppler".encode_utf16().chain([0]).collect();
        // Beide Zeichenketten bleiben bis zum Ende des Dialogaufrufs gültig.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
            )
        };
    }
    #[cfg(not(windows))]
    eprintln!("{error}");
}

const GUI_READY_FILE: &str = "HBK_GUI_READY_FILE";

/// Meldet dem Starter, dass die GUI bedienbar ist.
pub fn signal_gui_ready() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if let Some((root, _)) = installed_location(&exe) {
        install::hold_gui_ready(root)?;
    }
    let Some(path) = std::env::var_os(GUI_READY_FILE) else {
        return Ok(());
    };
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(format!(
            "GUI-Bereitschaft konnte nicht gemeldet werden: {error}"
        )),
    }
}
