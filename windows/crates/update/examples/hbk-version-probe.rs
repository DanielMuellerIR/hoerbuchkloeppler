//! Ausführbarer P1-Prüfstand für den echten Starter und den signierten Testkanal.
use hbk_update::{Config, RunGuard};
use std::path::Path;
use std::time::Duration;

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let version = option_env!("HBK_PROBE_VERSION").ok_or("HBK_PROBE_VERSION fehlt.")?;
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let command = args.first().and_then(|arg| arg.to_str());
    if command == Some("--hbk-install-health") {
        if option_env!("HBK_PROBE_FAILURE") == Some("health") {
            return Err("Simulierter Laufzeitdefekt.".into());
        }
        println!("HBK-HEALTH {version}");
        return Ok(());
    }

    let _guard = RunGuard::for_current_exe()?;
    match command {
        Some("--version") => println!("{version}"),
        Some("--apply-test-update") => {
            let config = Config::embedded()?.ok_or("Kein privater Updatekanal konfiguriert.")?;
            let offer = config
                .check(version)?
                .ok_or("Kein neueres Update gefunden.")?;
            println!(
                "{} ({} Byte)\n{}",
                offer.version(),
                offer.size(),
                offer.notes()
            );
            // Dieses Beispiel übernimmt die Rolle der GUI. Es darf sich
            // selbst bei der Suche nach aktiven CLI-Läufen nicht mitzählen.
            drop(_guard);
            config.handoff(&offer)?;
        }
        Some("--hold") if args.len() == 2 => {
            std::fs::write(Path::new(&args[1]), version).map_err(|error| error.to_string())?;
            std::thread::sleep(Duration::from_secs(30));
        }
        None if option_env!("HBK_PROBE_FAILURE") == Some("startup") => {
            return Err("Simulierter Programmstartfehler.".into());
        }
        None => {
            let exe = std::env::current_exe().map_err(|error| error.to_string())?;
            let path = exe.parent().ok_or("Probeprogramm ohne Ordner.")?;
            std::fs::write(path.join("probe-started.txt"), version)
                .map_err(|error| error.to_string())?;
            hbk_update::signal_gui_ready()?;
        }
        _ => return Err("Unbekannter Probenbefehl.".into()),
    }
    Ok(())
}
