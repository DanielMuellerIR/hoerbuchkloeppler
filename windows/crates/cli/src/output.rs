use serde_json::{json, Value};
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::{mpsc, Mutex};
use std::time::Duration;

pub struct Output {
    pub json: bool,
    interactive: bool,
    state: Mutex<State>,
}

struct State {
    phase: String,
    progress: f64,
    rendered_at: Option<(usize, usize)>,
    mouth_open: bool,
    last_text_phase: String,
}

impl Output {
    pub fn new(json: bool) -> Self {
        Self {
            json,
            interactive: !json && io::stdout().is_terminal() && enable_escape_sequences(),
            state: Mutex::new(State {
                phase: "input".into(),
                progress: 0.0,
                rendered_at: None,
                mouth_open: true,
                last_text_phase: String::new(),
            }),
        }
    }

    pub fn text(&self, message: impl AsRef<str>) {
        self.log(message.as_ref());
    }

    pub fn log(&self, message: &str) {
        if self.json {
            eprintln!("{message}");
        } else {
            self.console(message);
        }
    }

    fn console(&self, message: &str) {
        let mut state = self.state.lock().unwrap();
        let mut stdout = io::stdout().lock();
        clear(&mut state, &mut stdout);
        let _ = writeln!(stdout, "{message}");
    }

    pub fn clear(&self) {
        clear(&mut self.state.lock().unwrap(), &mut io::stdout().lock());
    }

    pub fn line(&self, value: &Value) {
        let _ = writeln!(io::stdout().lock(), "{value}");
    }

    pub fn started(&self, targets: &[PathBuf]) {
        self.state.lock().unwrap().phase = "preparing".into();
        if self.json {
            self.line(&report("started", "preparing", 0.0, targets, None));
        }
    }

    pub fn progress(&self, phase: &str, value: f64, message: &str, targets: &[PathBuf]) {
        let value = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut state = self.state.lock().unwrap();
        let changed = state.phase != phase || state.progress != value;
        state.phase = phase.to_owned();
        state.progress = value;
        if self.json {
            if !message.is_empty() {
                eprintln!("{message}");
            }
            if changed {
                self.line(&report("progress", phase, value, targets, None));
            }
            return;
        }

        let mut stdout = io::stdout().lock();
        clear(&mut state, &mut stdout);
        if !message.is_empty() {
            let _ = writeln!(stdout, "{message}");
        }
        if self.interactive {
            draw(&mut state, &mut stdout);
        } else if state.last_text_phase != phase {
            state.last_text_phase = phase.to_owned();
            let _ = writeln!(stdout, "Status: {}", phase_text(phase));
        }
    }

    pub fn animate<T>(&self, work: impl FnOnce() -> T) -> T {
        if !self.interactive {
            return work();
        }
        std::thread::scope(|scope| {
            let (stop, tick) = mpsc::channel::<()>();
            scope.spawn(move || {
                while tick.recv_timeout(Duration::from_millis(200))
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    let mut state = self.state.lock().unwrap();
                    if state.rendered_at.is_some() {
                        state.mouth_open = !state.mouth_open;
                        let mut stdout = io::stdout().lock();
                        clear(&mut state, &mut stdout);
                        draw(&mut state, &mut stdout);
                    }
                }
            });
            let result = work();
            drop(stop);
            result
        })
    }

    pub fn finished(&self, event: &str, outputs: &[PathBuf]) {
        if self.json {
            let state = self.state.lock().unwrap();
            self.line(&report(
                event,
                &state.phase,
                state.progress,
                outputs,
                Some(event == "finished"),
            ));
        }
    }

    pub fn prompt_visible(&self) -> bool {
        io::stdin().is_terminal()
            && if self.json {
                io::stderr().is_terminal()
            } else {
                io::stdout().is_terminal()
            }
    }

    pub fn prompt(&self, message: &str) {
        if self.json {
            let mut writer = io::stderr().lock();
            let _ = write!(writer, "{message}");
            let _ = writer.flush();
        } else {
            let mut writer = io::stdout().lock();
            let _ = write!(writer, "{message}");
            let _ = writer.flush();
        }
    }
}

fn report(
    event: &str,
    phase: &str,
    progress: f64,
    outputs: &[PathBuf],
    success: Option<bool>,
) -> Value {
    let outputs = outputs
        .iter()
        .map(|path| path.to_string_lossy())
        .collect::<Vec<_>>();
    json!({ "schemaVersion": 2, "event": event, "phase": phase, "progress": progress,
            "outputs": outputs, "success": success })
}

fn phase_text(phase: &str) -> &'static str {
    match phase {
        "measuring_loudness" => "Lautheit wird gemessen",
        "decoding" => "Audio wird vorbereitet",
        "encoding" => "Audio wird kodiert",
        "muxing" => "Hörbuch wird geschrieben",
        _ => "Konvertierung wird vorbereitet",
    }
}

fn draw(state: &mut State, stdout: &mut impl Write) {
    let (columns, rows) = terminal_size();
    if columns < 3 || rows < 2 {
        return;
    }
    let status = phase_text(&state.phase);
    let filled = (state.progress * 20.0) as usize;
    let cursor = if state.mouth_open || filled == 20 {
        "ᗧ"
    } else {
        "○"
    };
    let line = format!(
        "Status: {status} | {}{}{} | {:3.0}%",
        " ".repeat(filled),
        cursor,
        "•".repeat(19usize.saturating_sub(filled)),
        state.progress * 100.0
    );
    // Diese Statuszeile enthält ausschließlich festes, einspaltiges Layout
    // und einen Prozentwert. Eine Spalte frei lassen, damit sie nicht umbricht.
    let capped: String = line.chars().take(columns - 1).collect();
    let _ = writeln!(stdout, "{capped}");
    let _ = stdout.flush();
    state.rendered_at = Some((columns, rows));
}

fn clear(state: &mut State, stdout: &mut impl Write) {
    if let Some(size) = state.rendered_at.take() {
        // Nach einem Resize kann der Cursor in einer anderen physischen
        // Zeile stehen. In diesem Fall keine vorhergehenden Logs löschen.
        let _ = write!(
            stdout,
            "{}",
            if terminal_size() == size {
                "\x1b[1A\x1b[2K\x1b[G"
            } else {
                "\r"
            }
        );
    }
}

#[cfg(windows)]
fn terminal_size() -> (usize, usize) {
    use windows_sys::Win32::System::Console::{
        GetConsoleScreenBufferInfo, GetStdHandle, CONSOLE_SCREEN_BUFFER_INFO, STD_OUTPUT_HANDLE,
    };
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    let handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    if unsafe { GetConsoleScreenBufferInfo(handle, &mut info) } != 0 {
        let rect = info.srWindow;
        return (
            (rect.Right - rect.Left + 1) as usize,
            (rect.Bottom - rect.Top + 1) as usize,
        );
    }
    (80, 24)
}

#[cfg(unix)]
fn terminal_size() -> (usize, usize) {
    // Ein Pseudoterminal kann noch keine Maße gesetzt haben.
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0
        && size.ws_col != 0
        && size.ws_row != 0
    {
        return (usize::from(size.ws_col), usize::from(size.ws_row));
    }
    (80, 24)
}

#[cfg(windows)]
fn enable_escape_sequences() -> bool {
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        STD_OUTPUT_HANDLE,
    };
    // ANSI-Ausgabe nur aktivieren, wenn die wirkliche Konsole sie unterstützt.
    unsafe {
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0;
        GetConsoleMode(handle, &mut mode) != 0
            && SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
    }
}

#[cfg(unix)]
fn enable_escape_sequences() -> bool {
    true
}
