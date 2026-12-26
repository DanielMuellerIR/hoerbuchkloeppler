#![cfg_attr(windows, windows_subsystem = "windows")]

use hbk_update::{current_directory, install, Config, GUI};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

#[cfg(windows)]
mod user_path;

#[cfg(feature = "windows-probe")]
mod probe;

fn main() {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(feature = "windows-probe")]
    if probe::dispatch(&args) {
        return;
    }
    let quiet = args.last().is_some_and(|arg| arg == "--quiet");
    if quiet {
        args.pop();
    }
    if let Err(error) = run(&args) {
        if !quiet {
            hbk_update::show_error(&error);
        }
        std::process::exit(1);
    }
}

fn run(args: &[std::ffi::OsString]) -> Result<(), String> {
    let root = current_directory()?;
    match args.first().and_then(|arg| arg.to_str()) {
        Some("bootstrap") if args.len() == 3 => {
            let version = args[2].to_str().ok_or("Paketversion fehlt.")?;
            install::bootstrap(&root, Path::new(&args[1]), version)
        }
        Some("update") if args.len() == 4 => {
            let config = Config::embedded()?.ok_or("Kein privater Updatekanal konfiguriert.")?;
            let current = args[1].to_str().ok_or("Installierte Version fehlt.")?;
            let expected = args[2].to_str().ok_or("Bestätigte Version fehlt.")?;
            let identity = args[3].to_str().ok_or("Bestätigtes Angebot fehlt.")?;
            let result = install::apply(
                &root,
                &config,
                current,
                expected,
                identity,
                Duration::from_secs(3),
            );
            if let Err(error) = result {
                hbk_update::show_error(&error);
            }
            Command::new(root.join(GUI))
                .spawn()
                .map_err(|error| error.to_string())?;
            Ok(())
        }
        #[cfg(windows)]
        Some("add-path") if args.len() == 1 => user_path::add(&root),
        #[cfg(windows)]
        Some("uninstall") if args.len() == 1 => {
            install::uninstall(&root, || user_path::remove(&root))
        }
        _ => Err("Unbekannter Installationsbefehl.".into()),
    }
}
