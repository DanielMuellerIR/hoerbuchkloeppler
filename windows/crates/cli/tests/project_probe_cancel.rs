use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ROLE_ENV: &str = "HBK_PROBE_TEST_ROLE";
const MARKER_ENV: &str = "HBK_PROBE_TEST_MARKER";
const ROLE_DIRECT_EXPORT_TOOLS: &str = "direct_export_tools";

fn main() {
    // Zuerst am eigenen Programmnamen erkennen, ob dieser Prozess als Fake-Werkzeug läuft;
    // Kindprozesse von `probe-runner` erben sonst `ROLE_ENV`.
    if let Ok(marker) = std::env::var(MARKER_ENV) {
        if let Some(stem) = current_exe_stem() {
            if stem.eq_ignore_ascii_case("ffmpeg") {
                println!("ffmpeg version 9.1");
                return;
            }
            if stem.eq_ignore_ascii_case("ffprobe") {
                write_marker(Path::new(&marker));
                thread::sleep(Duration::from_secs(30));
                return;
            }
        }
    }
    if std::env::var(ROLE_ENV).ok().as_deref() == Some(ROLE_DIRECT_EXPORT_TOOLS) {
        run_direct_export_tools_child();
        return;
    }

    verify_direct_export_tools_cancel();
    verify_cli_project_probe_cancel();
    println!("OK: Abbruch während laufender Versionsprüfung (direkt und CLI-Projektlauf)");
}

fn current_exe_stem() -> Option<String> {
    std::env::current_exe()
        .ok()?
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
}

fn write_marker(path: &Path) {
    let temp = path.with_extension("tmp");
    fs::write(&temp, b"ready").expect("Marker-Tempdatei schreiben");
    fs::rename(&temp, path).expect("Marker atomar bereitstellen");
}

fn wait_for_marker(path: &Path, timeout: Duration) {
    let start = Instant::now();
    while !path.is_file() {
        assert!(
            start.elapsed() < timeout,
            "Kontrolliert wartendes ffprobe hat keinen Marker geschrieben: {}",
            path.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "hbk-probe-cancel-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("Testverzeichnis anlegen");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        for _ in 0..20 {
            match fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) if cfg!(windows) && error.kind() == std::io::ErrorKind::PermissionDenied => {
                    thread::sleep(Duration::from_millis(100));
                }
                Err(_) => return,
            }
        }
    }
}

fn exe_name(base: &str) -> String {
    format!("{base}{}", std::env::consts::EXE_SUFFIX)
}

fn prepare_fake_tools(isolated_dir: &Path) {
    let self_exe = std::env::current_exe().expect("Test-Binary-Pfad");
    let tools = isolated_dir.join("tools");
    fs::create_dir_all(&tools).expect("tools-Ordner anlegen");
    fs::copy(&self_exe, tools.join(exe_name("ffmpeg"))).expect("Fake-ffmpeg kopieren");
    fs::copy(&self_exe, tools.join(exe_name("ffprobe"))).expect("Fake-ffprobe kopieren");
}

fn run_direct_export_tools_child() {
    let marker = PathBuf::from(std::env::var(MARKER_ENV).expect("Marker-Pfad fehlt"));
    let cancel = AtomicBool::new(false);
    let (tx, rx) = mpsc::channel();
    let result = thread::scope(|scope| {
        let cancel_ref = &cancel;
        let marker_ref = &marker;
        scope.spawn(move || {
            wait_for_marker(marker_ref, Duration::from_secs(5));
            let triggered_at = Instant::now();
            cancel_ref.store(true, Ordering::Release);
            let _ = tx.send(triggered_at);
        });
        hbk_import::export_tools(&cancel)
    });
    let triggered_at = rx
        .recv_timeout(Duration::from_secs(1))
        .expect("Abbruch-Zeitstempel erwartet");
    let elapsed = triggered_at.elapsed();
    let error = result.expect_err("export_tools muss bei Abbruch fehlschlagen");
    assert!(
        error.contains("ffprobe") && error.contains("abgebrochen"),
        "Unerwartete Fehlermeldung statt ffprobe-Abbruch: {error}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "export_tools hat Abbruch nicht zeitnah weitergegeben ({elapsed:?} statt deutlich unter 8s Timeout)"
    );
}

fn verify_direct_export_tools_cancel() {
    let work = TempDir::new("direct");
    let isolated = work.path().join("isoliert");
    prepare_fake_tools(&isolated);
    let runner = isolated.join(exe_name("probe-runner"));
    fs::copy(
        std::env::current_exe().expect("Test-Binary-Pfad"),
        &runner,
    )
    .expect("Test-Runner kopieren");
    let marker = work.path().join("ffprobe-started");
    let output = Command::new(&runner)
        .env(ROLE_ENV, ROLE_DIRECT_EXPORT_TOOLS)
        .env(MARKER_ENV, &marker)
        .output()
        .expect("Direkten export_tools-Test starten");
    assert!(
        output.status.success(),
        "Direkter export_tools-Abbruchtest fehlgeschlagen ({:?})\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn write_minimal_project(work: &Path) -> PathBuf {
    let audio = work.join("eins.wav");
    fs::write(&audio, b"").expect("Dummy-Quelle schreiben");
    let project = work.join("probe.hkproject");
    let source_id = "00000000-0000-4000-8000-000000000001";
    let section_id = "00000000-0000-4000-8000-000000000002";
    let data = json!({
        "formatVersion": 1,
        "sources": [{
            "id": source_id,
            "location": { "path": "eins.wav", "isRelative": true },
            "readLocation": { "path": "eins.wav", "isRelative": true },
            "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        }],
        "sections": [{
            "id": section_id,
            "sourceID": source_id,
            "start": 0.0,
            "duration": 1.0,
            "title": "Kapitel 1"
        }],
        "metadata": {
            "title": "Abbruchtest",
            "author": "Test",
            "genre": "Hörbuch"
        },
        "settings": {
            "sampleRate": 32000,
            "bitrate": "48k",
            "isMono": true
        }
    });
    fs::write(
        &project,
        serde_json::to_vec(&data).expect("Projekt serialisieren"),
    )
    .expect("Projektdatei schreiben");
    project
}

fn wait_with_timeout(child: &mut Child, timeout: Duration) -> std::process::ExitStatus {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("Kindstatus abfragen") {
            return status;
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            panic!("CLI hat nach Abbruchsignal nicht innerhalb von {timeout:?} beendet");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn signal_supported() -> bool {
    true
}

#[cfg(unix)]
fn configure_child(_command: &mut Command) {}

#[cfg(unix)]
fn send_cancel_signal(pid: u32) {
    let result = unsafe { libc::kill(pid as libc::pid_t, libc::SIGINT) };
    assert_eq!(result, 0, "SIGINT an CLI-Prozess fehlgeschlagen");
}

#[cfg(windows)]
fn signal_supported() -> bool {
    use windows_sys::Win32::System::Console::GetConsoleProcessList;
    let mut pids = [0u32; 1];
    unsafe { GetConsoleProcessList(pids.as_mut_ptr(), 1) != 0 }
}

#[cfg(windows)]
fn configure_child(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP);
}

#[cfg(windows)]
fn send_cancel_signal(pid: u32) {
    use windows_sys::Win32::System::Console::{GenerateConsoleCtrlEvent, CTRL_BREAK_EVENT};
    let result = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) };
    assert_ne!(result, 0, "CTRL_BREAK_EVENT an CLI-Prozessgruppe fehlgeschlagen");
}

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn verify_cli_project_probe_cancel() {
    if !signal_supported() {
        eprintln!(
            "HINWEIS: CLI-Signaltest übersprungen (kein gemeinsamer Windows-Konsolenhandle); direkter export_tools-Abbruch wurde geprüft."
        );
        return;
    }

    let work = TempDir::new("cli");
    let isolated = work.path().join("isoliert");
    prepare_fake_tools(&isolated);
    let cli = isolated.join(exe_name("kloeppler"));
    fs::copy(env!("CARGO_BIN_EXE_kloeppler"), &cli).expect("kloeppler kopieren");

    let project = write_minimal_project(work.path());
    let output_dir = work.path().join("nicht-angelegt");
    let output_file = output_dir.join("Buch.m4b");
    let marker = work.path().join("cli-ffprobe-started");

    let mut command = Command::new(&cli);
    command
        .args([
            "--project",
            project.to_str().expect("UTF-8-Projektpfad"),
            "--output",
            output_file.to_str().expect("UTF-8-Ausgabepfad"),
            "--format",
            "json",
        ])
        .env(MARKER_ENV, &marker)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_child(&mut command);

    let mut child = ChildGuard(Some(command.spawn().expect("Isolierte CLI starten")));
    let child_ref = child.0.as_mut().unwrap();
    let stdout_pipe = child_ref.stdout.take().expect("stdout-Pipe");
    let stderr_pipe = child_ref.stderr.take().expect("stderr-Pipe");
    let stdout_reader = thread::spawn(move || std::io::read_to_string(stdout_pipe).unwrap());
    let stderr_reader = thread::spawn(move || std::io::read_to_string(stderr_pipe).unwrap());

    wait_for_marker(&marker, Duration::from_secs(5));
    let signalled_at = Instant::now();
    send_cancel_signal(child_ref.id());

    let status = wait_with_timeout(child_ref, Duration::from_secs(10));
    child.0 = None;
    let elapsed = signalled_at.elapsed();
    let stdout = stdout_reader.join().expect("stdout lesen");
    let stderr = stderr_reader.join().expect("stderr lesen");

    assert_eq!(
        status.code(),
        Some(130),
        "Erwarteter Exit 130 nach Abbruch während Versionsprüfung (stdout={stdout:?}, stderr={stderr:?})"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "CLI-Abbruch während Versionsprüfung dauerte {elapsed:?} (zu nah am 8s-Timeout; stdout={stdout:?}, stderr={stderr:?})"
    );

    let lines: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("Gültiges JSONL-Event"))
        .collect();
    assert_eq!(
        lines.len(),
        1,
        "Genau ein terminales JSONL-Event erwartet: {lines:?}"
    );
    assert_eq!(lines[0]["schemaVersion"], 2, "{lines:?}");
    assert_eq!(lines[0]["event"], "cancelled", "{lines:?}");
    assert_eq!(lines[0]["success"], false, "{lines:?}");
    assert_eq!(lines[0]["outputs"], json!([]), "{lines:?}");
    assert!(
        !output_dir.exists(),
        "Zielordner darf bei Abbruch während Versionsprüfung nicht angelegt werden: {}",
        output_dir.display()
    );
}
