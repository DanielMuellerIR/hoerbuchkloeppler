use crate::decoder::{prepare_pipe, Decoder};
use crate::pcm::{self, CHANNELS, FRAME_BYTES, RATE};
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdin, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

// Ein Schreibblock bleibt unter PIPE_BUF (4096 Byte unter Linux).
const CHUNK_BYTES: usize = RATE as usize / 50 * FRAME_BYTES;
const POLL: Duration = Duration::from_millis(5);
const STALL: Duration = Duration::from_secs(8);
const START_TIMEOUT: Duration = Duration::from_secs(10);

type Position = Result<Option<f64>, String>;

pub struct Player {
    stop: mpsc::Sender<()>,
    worker: Option<JoinHandle<()>>,
    position: Arc<Mutex<Position>>,
}

impl Player {
    pub fn start(tools: &Path, file: &Path, start: f64, duration: f64) -> Result<Self, String> {
        let source = pcm::decoder(tools, file, start, duration)?;
        let mut audio = Command::new("/usr/bin/paplay");
        // Die Positionsmeldungen müssen englisch bleiben. Die reine C-Locale
        // lehnt aber schon beim Start die Umlaute im Clientnamen ab.
        audio.env("LC_ALL", "C.UTF-8").env_remove("LANGUAGE").args([
            "--raw",
            "--format=s16le",
            "--latency-msec=100",
            "--process-time-msec=20",
            "--client-name=Hörbuchklöppler",
            "--stream-name=Kapitelwiedergabe",
            "--verbose",
        ]);
        audio.arg(format!("--rate={RATE}"));
        audio.arg(format!("--channels={CHANNELS}"));
        Self::spawn(source, audio, duration)
    }

    fn spawn(source: Command, audio: Command, duration: f64) -> Result<Self, String> {
        let (stop, inbox) = mpsc::channel();
        let (ready, result) = mpsc::sync_channel(1);
        let position = Arc::new(Mutex::new(Ok(Some(0.0))));
        let worker_position = Arc::clone(&position);
        let worker = thread::Builder::new()
            .name("hbk-pulse".into())
            .spawn(move || {
                let mut ready = Some(ready);
                let result = run(
                    source,
                    audio,
                    duration,
                    &inbox,
                    &worker_position,
                    &mut ready,
                );
                *worker_position.lock().unwrap() = result.clone().map(|()| None);
                if let Some(ready) = ready {
                    let _ = ready.send(result);
                }
            })
            .map_err(|error| error.to_string())?;
        let player = Self {
            stop,
            worker: Some(worker),
            position,
        };
        result
            .recv_timeout(START_TIMEOUT)
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => "Zeitlimit beim Start der Wiedergabe erreicht.",
                mpsc::RecvTimeoutError::Disconnected => {
                    "Der Wiedergabethread wurde unerwartet beendet."
                }
            })??;
        Ok(player)
    }

    pub fn position(&self) -> Position {
        self.position.lock().unwrap().clone()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        // Der Worker verwendet nur nichtblockierende Pipes. Beim Verlassen
        // beendet er paplay und FFmpeg und holt beide Kindprozesse ab.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run(
    source: Command,
    audio: Command,
    duration: f64,
    stop: &mpsc::Receiver<()>,
    position: &Mutex<Position>,
    ready: &mut Option<mpsc::SyncSender<Result<(), String>>>,
) -> Result<(), String> {
    let mut decoder = Decoder::start(source)?;
    let mut device = AudioDevice::start(audio)?;
    let mut last_input = Instant::now();
    let mut submitted = 0_usize;
    let mut played = 0.0_f64;
    loop {
        device.read_status()?;
        if let Some(status) = device.child.try_wait().map_err(|error| error.to_string())? {
            device.read_status()?;
            if status.success() && device.input.is_none() {
                return Ok(());
            }
            return Err(device.failure(&format!("paplay beendet ({status})")));
        }
        if device.input.is_some() {
            decoder.read_audio(CHUNK_BYTES)?;
            decoder.read_diagnostics()?;
            let bytes = decoder.pending.len() / FRAME_BYTES * FRAME_BYTES;
            if bytes > 0 {
                let written = device.write(&decoder.pending[..bytes])?;
                if written > 0 {
                    decoder.pending.drain(..written);
                    submitted += written;
                    last_input = Instant::now();
                }
            } else if decoder.finished()? {
                if !decoder.pending.is_empty() {
                    return Err("FFmpeg lieferte einen unvollständigen PCM-Frame.".into());
                }
                if submitted == 0 {
                    return Err("Die Audioquelle enthält keinen abspielbaren Abschnitt.".into());
                }
                // EOF fordert paplay zum Leeren seines Puffers auf. Bis es
                // beendet ist, lässt sich die Wiedergabe weiter abbrechen.
                device.input.take();
                last_input = Instant::now();
            }
        }

        let queued_seconds = submitted as f64 / (f64::from(RATE) * FRAME_BYTES as f64);
        if let Some(seconds) = device.seconds {
            played = played.max(seconds.min(queued_seconds).min(duration));
            *position.lock().unwrap() = Ok(Some(played));
        }
        if device.started && submitted > 0 {
            if let Some(ready) = ready.take() {
                let _ = ready.send(Ok(()));
            }
        }
        if last_input.elapsed() >= STALL {
            return Err(device.failure("Zeitlimit beim Übertragen der Audiodaten erreicht"));
        }
        if stop.recv_timeout(POLL) != Err(mpsc::RecvTimeoutError::Timeout) {
            return Ok(());
        }
    }
}

struct AudioDevice {
    child: Child,
    input: Option<ChildStdin>,
    status: ChildStderr,
    line: Vec<u8>,
    diagnostics: Vec<u8>,
    seconds: Option<f64>,
    started: bool,
}

impl AudioDevice {
    fn start(mut command: Command) -> Result<Self, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Audioausgabe mit paplay konnte nicht starten: {error}"))?;
        let input = child.stdin.take();
        let status = child.stderr.take().expect("Stderr ist eine Pipe");
        let device = Self {
            child,
            input,
            status,
            line: Vec::new(),
            diagnostics: Vec::new(),
            seconds: None,
            started: false,
        };
        prepare_pipe(device.input.as_ref().expect("Stdin ist eine Pipe"))
            .and_then(|()| prepare_pipe(&device.status))
            .map_err(|error| device.failure(&error.to_string()))?;
        Ok(device)
    }

    fn write(&mut self, data: &[u8]) -> Result<usize, String> {
        match self.input.as_mut().expect("Stdin ist offen").write(data) {
            Ok(bytes) => Ok(bytes),
            Err(error) if retry_read_or_write(&error) => Ok(0),
            Err(error) => {
                self.read_status()?;
                Err(self.failure(&error.to_string()))
            }
        }
    }

    fn read_status(&mut self) -> Result<(), String> {
        let mut buffer = [0; 4096];
        let bytes = match self.status.read(&mut buffer) {
            Ok(0) => {
                self.parse_status();
                self.line.clear();
                return Ok(());
            }
            Ok(bytes) => bytes,
            Err(error) if retry_read_or_write(&error) => return Ok(()),
            Err(error) => return Err(self.failure(&error.to_string())),
        };
        for &byte in &buffer[..bytes] {
            if matches!(byte, b'\r' | b'\n') {
                self.parse_status();
                self.line.clear();
            } else if self.line.len() < 1024 {
                self.line.push(byte);
            }
        }
        Ok(())
    }

    fn parse_status(&mut self) {
        if self.line.is_empty() {
            return;
        }
        // paplay meldet mit LC_ALL=C zum Beispiel `Time: 0.043 sec; Latency: 69978 usec.`.
        let line = String::from_utf8_lossy(&self.line);
        if let Some(value) = line.trim_start().strip_prefix("Time:") {
            if let Some(seconds) = value
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<f64>().ok())
            {
                if seconds.is_finite() && seconds >= 0.0 {
                    self.started = true;
                    self.seconds = Some(self.seconds.map_or(seconds, |prior| prior.max(seconds)));
                }
            }
        } else {
            self.started |= line.starts_with("Stream successfully created")
                || line.starts_with("Stream started");
            if self.diagnostics.len() + self.line.len() + 1 <= 4096 {
                self.diagnostics.extend_from_slice(&self.line);
                self.diagnostics.push(b'\n');
            }
        }
    }

    fn failure(&self, detail: &str) -> String {
        let diagnostics = String::from_utf8_lossy(&self.diagnostics);
        format!(
            "Wiedergabe am Audiogerät fehlgeschlagen: {detail}\n{}",
            diagnostics.trim()
        )
    }
}

impl Drop for AudioDevice {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn retry_read_or_write(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Benötigt FFmpeg in HBK_TEST_TOOLS und ein aktives PulseAudio-Gerät."]
    fn pulse_reports_position_and_stops() {
        let tools = std::env::var_os("HBK_TEST_TOOLS").expect("FFmpeg-Ordner setzen");
        let tools = Path::new(&tools);
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("Hörprobe.wav");
        assert!(Command::new(tools.join("ffmpeg"))
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=44100:cl=mono:d=2"
            ])
            .arg(&source)
            .status()
            .unwrap()
            .success());
        let start = || Player::start(tools, &source, 0.0, 1.5).unwrap();
        let player = start();
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut last = 0.0;
        while let Some(time) = player.position().unwrap() {
            assert!((last..=1.5).contains(&time));
            assert!(Instant::now() < deadline);
            last = time;
            thread::sleep(Duration::from_millis(10));
        }
        assert!(last > 0.8);

        let player = start();
        let stop = Instant::now();
        drop(player);
        assert!(stop.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn stop_reaps_decoder_and_sink_without_a_reader() {
        let temp = tempfile::tempdir().unwrap();
        let source_pid = temp.path().join("decoder.pid");
        let audio_pid = temp.path().join("audio.pid");
        let mut source = Command::new("/bin/sh");
        source
            .args([
                "-c",
                r#"printf '%s\n' "$$" > "$1"; exec /bin/cat /dev/zero"#,
                "decoder-fixture",
            ])
            .arg(&source_pid);
        let mut audio = Command::new("/bin/sh");
        audio
            .args([
                "-c",
                r#"printf '%s\n' "$$" > "$1"
                printf 'Stream started.\nTime: 0.020 sec; Latency: 100000 usec.\rTime: 0.010 sec; Latency: 100000 usec.\r' >&2
                exec /bin/sleep 30"#,
                "audio-fixture",
            ])
            .arg(&audio_pid);

        let player = Player::spawn(source, audio, 1.0).unwrap();
        // Der Audioprozess liest kein PCM. Der Decoder füllt seine Pipe und
        // der Positionswert darf durch eine rückläufige Meldung nicht sinken.
        thread::sleep(Duration::from_millis(150));
        assert_eq!(player.position().unwrap(), Some(0.020));
        let before_stop = Instant::now();
        drop(player);
        assert!(before_stop.elapsed() < Duration::from_secs(1));
        for path in [source_pid, audio_pid] {
            let pid = std::fs::read_to_string(path)
                .unwrap()
                .trim()
                .parse::<libc::pid_t>()
                .unwrap();
            assert!(pid > 0);
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
            assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
        }
    }
}
