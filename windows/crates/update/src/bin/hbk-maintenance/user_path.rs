use std::io;
use std::path::Path;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_EXPAND_SZ};
use winreg::types::ToRegValue;
use winreg::RegKey;

const MARKER: &str = r"Software\Hoerbuchkloeppler\Install";
const PATH_ADDED: &str = "AddedPath";

pub fn add(root: &Path) -> Result<(), String> {
    let root = root
        .to_str()
        .filter(|path| !path.contains(';'))
        .ok_or("Installationsordner kann nicht in PATH eingetragen werden.")?;
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let (env, _) = user.create_subkey("Environment").map_err(message)?;
    let path = current(&env)?;
    if path
        .split(';')
        .any(|entry| entry.eq_ignore_ascii_case(root))
    {
        return Ok(());
    }
    let (marker, _) = user.create_subkey(MARKER).map_err(message)?;
    let edited = if path.is_empty() {
        root.into()
    } else {
        format!("{path};{root}")
    };
    marker.set_value(PATH_ADDED, &root).map_err(message)?;
    if let Err(error) = replace(&env, &edited) {
        let _ = marker.delete_value(PATH_ADDED);
        return Err(error);
    }
    notify();
    Ok(())
}

pub fn remove(root: &Path) -> Result<(), String> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let marker = match user.open_subkey_with_flags(MARKER, KEY_READ | KEY_WRITE) {
        Ok(marker) => marker,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(message(error)),
    };
    let added: String = match marker.get_value(PATH_ADDED) {
        Ok(added) => added,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(message(error)),
    };
    if root.to_str() == Some(added.as_str()) {
        let env = user
            .open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)
            .map_err(message)?;
        let path = current(&env)?;
        let mut entries: Vec<_> = path.split(';').collect();
        if let Some(position) = entries.iter().rposition(|entry| *entry == added) {
            entries.remove(position);
            replace(&env, &entries.join(";"))?;
            notify();
        }
    }
    marker.delete_value(PATH_ADDED).map_err(message)
}

fn current(env: &RegKey) -> Result<String, String> {
    match env.get_value("Path") {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(message(error)),
    }
}

fn replace(env: &RegKey, path: &str) -> Result<(), String> {
    let mut value = path.to_reg_value();
    value.vtype = match env.get_raw_value("Path") {
        Ok(previous) => previous.vtype,
        Err(error) if error.kind() == io::ErrorKind::NotFound => REG_EXPAND_SZ,
        Err(error) => return Err(message(error)),
    };
    env.set_raw_value("Path", &value).map_err(message)
}

fn notify() {
    let text: Vec<_> = "Environment".encode_utf16().chain([0]).collect();
    // Bei WM_SETTINGCHANGE bleibt die Zeichenkette während des Aufrufs gültig.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            text.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            1000,
            std::ptr::null_mut(),
        )
    };
}

fn message(error: io::Error) -> String {
    format!("Benutzer-PATH konnte nicht geändert werden: {error}")
}
