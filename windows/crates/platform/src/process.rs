use std::io;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "process_unix.rs"]
mod native;
#[cfg(windows)]
#[path = "process_windows.rs"]
mod native;

/// Führt ein Medienwerkzeug direkt aus. Überschreitet die kombinierte Ausgabe
/// das Limit, werden der Prozessbaum beendet und ein Fehler zurückgegeben.
pub fn run(
    command: &mut Command,
    cancel: &AtomicBool,
    timeout: Duration,
    max_bytes: usize,
) -> Result<Output, String> {
    let start = Instant::now();
    if cancel.load(Ordering::Acquire) {
        return Err("Prozess abgebrochen".into());
    }
    if timeout.is_zero() {
        return Err("Zeitlimit für Prozess erreicht".into());
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut tree = native::Tree::start(command).map_err(|error| {
        format!(
            "Prozess {:?} konnte nicht starten: {error}",
            command.get_program()
        )
    })?;
    let mut out = tree.child.stdout.take().expect("Stdout ist eine Pipe");
    let mut err = tree.child.stderr.take().expect("Stderr ist eine Pipe");
    native::prepare_pipe(&out).map_err(|error| error.to_string())?;
    native::prepare_pipe(&err).map_err(|error| error.to_string())?;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut out_done = false;
    let mut err_done = false;
    let mut exited = false;
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Prozess abgebrochen".into());
        }
        let remaining_time = timeout.saturating_sub(start.elapsed());
        if remaining_time.is_zero() {
            return Err("Zeitlimit für Prozess erreicht".into());
        }
        if !exited && tree.exited().map_err(|error| error.to_string())? {
            // Nach dem Hauptprozess dürfen Nachkommen keine Pipe offen halten.
            tree.stop();
            exited = true;
        }

        let mut progressed = false;
        if !out_done {
            let remaining = max_bytes - stdout.len() - stderr.len();
            (out_done, progressed) = drain(&mut out, &mut stdout, remaining)?;
        }
        if !err_done {
            let remaining = max_bytes - stdout.len() - stderr.len();
            let (done, read) = drain(&mut err, &mut stderr, remaining)?;
            err_done = done;
            progressed |= read;
        }
        if exited && out_done && err_done {
            let status = tree.child.wait().map_err(|error| error.to_string())?;
            return Ok(Output {
                status,
                stdout,
                stderr,
            });
        }
        if !progressed {
            thread::sleep(remaining_time.min(Duration::from_millis(5)));
        }
    }
}

fn drain(
    pipe: &mut impl native::Pipe,
    output: &mut Vec<u8>,
    remaining: usize,
) -> Result<(bool, bool), String> {
    let mut buffer = [0; 8192];
    let capacity = buffer.len().min(remaining.saturating_add(1));
    let bytes = match native::read_ready(pipe, &mut buffer[..capacity]) {
        Ok(bytes) => bytes,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            return Ok((false, false));
        }
        Err(error) => {
            return Err(format!(
                "Prozessausgabe konnte nicht gelesen werden: {error}"
            ))
        }
    };
    if bytes > remaining {
        return Err("Prozessausgabe überschreitet das Byte-Limit".into());
    }
    output.extend_from_slice(&buffer[..bytes]);
    Ok((bytes == 0, bytes != 0))
}
