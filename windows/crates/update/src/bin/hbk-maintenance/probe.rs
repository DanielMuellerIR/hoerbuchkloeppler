use hbk_update::{current_directory, install, Config, RunGuard};
use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant};

pub fn dispatch(args: &[OsString]) -> bool {
    let Some(command) = args.first().and_then(|arg| arg.to_str()) else {
        return false;
    };
    if !command.starts_with("probe-") {
        return false;
    }
    if let Err(error) = run(command, &args[1..]) {
        eprintln!("{error}");
        std::process::exit(1);
    }
    true
}

fn run(command: &str, args: &[OsString]) -> Result<(), String> {
    let root = current_directory()?;
    match (command, args) {
        ("probe-bootstrap", [package, version]) => {
            install::bootstrap(&root, Path::new(package), text(version)?)
        }
        ("probe-hold", [ready, release]) => {
            let _guard = RunGuard::shared(&root)?;
            std::fs::write(ready, "locked").map_err(|error| error.to_string())?;
            let start = Instant::now();
            while !Path::new(release).is_file() {
                if start.elapsed() >= Duration::from_secs(300) {
                    return Err("Zeitlimit der Sperrprobe erreicht.".into());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(())
        }
        ("probe-apply", [url, key, ca, expected]) => {
            let config = Config::loopback_probe(text(url)?, text(key)?, ca.into())?;
            let current = install::read_pointer(&root)?.active;
            let offer = config
                .check(&current)?
                .ok_or("Kein neueres Update gefunden.")?;
            if offer.version() != text(expected)? {
                return Err("Die angebotene Probeversion stimmt nicht.".into());
            }
            install::apply(
                &root,
                &config,
                &current,
                offer.version(),
                offer.identity(),
                Duration::ZERO,
            )
        }
        _ => Err("Unbekannter Probenbefehl.".into()),
    }
}

fn text(value: &OsString) -> Result<&str, String> {
    value
        .to_str()
        .ok_or_else(|| "Probenargument ist kein Unicode.".into())
}
