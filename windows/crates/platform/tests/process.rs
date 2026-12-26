use hbk_platform::run;
use std::io::{self, Write};
use std::process::{self, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

fn fixture(mode: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "child_fixture", "--nocapture"]);
    command.env("HBK_PLATFORM_FIXTURE", mode);
    command
}

#[test]
fn child_fixture() {
    let Ok(mode) = std::env::var("HBK_PLATFORM_FIXTURE") else {
        return;
    };
    match mode.as_str() {
        "streams" => {
            println!("Ausgabe");
            eprintln!("Fehlerstrom");
            process::exit(7);
        }
        "limit" => {
            io::stdout().write_all(&[b'a'; 3000]).unwrap();
            io::stderr().write_all(&[b'b'; 3000]).unwrap();
        }
        "parent" => {
            fixture("grandchild").spawn().unwrap().wait().unwrap();
            thread::sleep(Duration::from_secs(30));
        }
        "grandchild" => {
            let marker = std::env::var_os("HBK_PLATFORM_MARKER").unwrap();
            std::fs::write(&marker, b"gestartet").unwrap();
            thread::sleep(Duration::from_secs(1));
            std::fs::write(&marker, b"noch aktiv").unwrap();
        }
        _ => thread::sleep(Duration::from_secs(30)),
    }
}

#[test]
fn captures_both_streams_and_nonzero_status() {
    let output = run(
        &mut fixture("streams"),
        &AtomicBool::new(false),
        Duration::from_secs(5),
        8192,
    )
    .unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert!(String::from_utf8_lossy(&output.stdout).contains("Ausgabe"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Fehlerstrom"));
}

#[test]
fn combined_limit_applies_across_both_streams() {
    let error = run(
        &mut fixture("limit"),
        &AtomicBool::new(false),
        Duration::from_secs(5),
        4096,
    )
    .unwrap_err();
    assert!(error.contains("Byte-Limit"), "{error}");
}

#[test]
fn timeout_stops_long_running_process() {
    let start = Instant::now();
    let error = run(
        &mut fixture("sleep"),
        &AtomicBool::new(false),
        Duration::from_millis(100),
        8192,
    )
    .unwrap_err();
    assert!(error.contains("Zeitlimit"), "{error}");
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn cancels_owned_grandchild_without_stopping_an_independent_process() {
    let root = tempfile::tempdir().unwrap();
    let owned_marker = root.path().join("eigener-prozess");
    let other_marker = root.path().join("anderer-prozess");
    let mut independent = fixture("grandchild")
        .env("HBK_PLATFORM_MARKER", &other_marker)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let cancel = AtomicBool::new(false);
    let mut parent = fixture("parent");
    parent.env("HBK_PLATFORM_MARKER", &owned_marker);
    thread::scope(|scope| {
        let started = &owned_marker;
        let cancel = &cancel;
        scope.spawn(move || {
            let start = Instant::now();
            while !started.exists() && start.elapsed() < Duration::from_secs(3) {
                thread::sleep(Duration::from_millis(5));
            }
            cancel.store(true, Ordering::Release);
        });
        let error = run(&mut parent, cancel, Duration::from_secs(5), 8192).unwrap_err();
        assert!(error.contains("abgebrochen"), "{error}");
    });
    assert!(independent.wait().unwrap().success());
    assert_eq!(std::fs::read(other_marker).unwrap(), b"noch aktiv");
    thread::sleep(Duration::from_millis(150));
    assert_eq!(std::fs::read(owned_marker).unwrap(), b"gestartet");
}
