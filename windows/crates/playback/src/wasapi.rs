use crate::pcm::{self, Timeline, CHANNELS, FRAME_BYTES, RATE, SAMPLE_BYTES};
use std::io::{self, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::HRESULT;
use windows::Win32::Foundation::{ERROR_BROKEN_PIPE, ERROR_NO_DATA, HANDLE};
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IAudioClient, IAudioClock, IAudioRenderClient, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVE_FORMAT_PCM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Pipes::PeekNamedPipe;

const POLL: Duration = Duration::from_millis(4);
const STALL: Duration = Duration::from_secs(8);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

type Position = Result<Option<f64>, String>;

enum Control {
    Position(mpsc::SyncSender<Position>),
    Stop,
}

/// FFmpeg und die COM-Audiogeräte bleiben im Wiedergabethread. Der Host
/// besitzt nur den Kanal und kann Player daher in einem gemeinsamen Zustand halten.
pub struct Player {
    control: mpsc::Sender<Control>,
    worker: Option<JoinHandle<()>>,
    terminal: Arc<Mutex<Option<Position>>>,
}

impl Player {
    pub fn start(tools: &Path, file: &Path, start: f64, duration: f64) -> Result<Self, String> {
        let command = pcm::decoder(tools, file, start, duration)?;
        let (control, inbox) = mpsc::channel();
        let (ready, result) = mpsc::sync_channel(1);
        let terminal = Arc::new(Mutex::new(None));
        let worker_terminal = Arc::clone(&terminal);
        let worker = thread::Builder::new()
            .name("hbk-wasapi".into())
            .spawn(move || {
                let mut ready = Some(ready);
                let result = run(command, duration, &inbox, &mut ready);
                *worker_terminal
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) =
                    Some(result.clone().map(|()| None));
                if let Some(ready) = ready {
                    let result = result.and(Err(
                        "Die Audioquelle enthält keinen abspielbaren Abschnitt.".into(),
                    ));
                    let _ = ready.send(result);
                }
            })
            .map_err(|error| error.to_string())?;
        let player = Self {
            control,
            worker: Some(worker),
            terminal,
        };
        result
            .recv()
            .map_err(|_| "Der Wiedergabethread wurde unerwartet beendet.".to_string())??;
        Ok(player)
    }

    pub fn position(&self) -> Position {
        if let Some(result) = self.terminal() {
            return result;
        }
        let (reply, result) = mpsc::sync_channel(1);
        if self.control.send(Control::Position(reply)).is_ok() {
            if let Ok(position) = result.recv_timeout(Duration::from_secs(1)) {
                return position;
            }
        }
        self.terminal()
            .unwrap_or_else(|| Err("Die Wiedergabeposition ist derzeit nicht verfügbar.".into()))
    }

    fn terminal(&self) -> Option<Position> {
        self.terminal
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.control.send(Control::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run(
    command: Command,
    duration: f64,
    inbox: &mpsc::Receiver<Control>,
    ready: &mut Option<mpsc::SyncSender<Result<(), String>>>,
) -> Result<(), String> {
    let _com = ComThread::initialize()?;
    // Ohne Ausgabegerät sofort abbrechen. Die Quelle bleibt dabei ungeöffnet.
    let mut device = AudioDevice::open()?;
    let mut decoder = Decoder::start(command)?;
    let mut timeline = Timeline::default();
    let mut last_input = Instant::now();
    loop {
        let padding = device.padding()?;
        let played = device.seconds()?;
        // Bei voller Pufferung bleibt der Decoder per Pipe-Rückstau begrenzt.
        let available = device.capacity.saturating_sub(padding);
        if available > 0 {
            decoder.read_audio(available as usize * FRAME_BYTES)?;
        }
        decoder.read_diagnostics()?;
        let frames = available.min((decoder.pending.len() / FRAME_BYTES) as u32);
        let drained = timeline.drained(played, padding);
        if frames > 0 {
            last_input = Instant::now();
            if device.running && drained {
                // Im Leerlauf läuft die Geräte-Uhr weiter. Nach dem Neustart
                // wird nur die tatsächlich abgespielte Buchdauer fortgezählt.
                device.reset()?;
                timeline.reset();
            }
            device.write(&decoder.pending[..frames as usize * FRAME_BYTES], frames)?;
            decoder.pending.drain(..frames as usize * FRAME_BYTES);
            timeline.submit(frames);
            if !device.running {
                device.start()?;
                if let Some(ready) = ready.take() {
                    let _ = ready.send(Ok(()));
                }
            }
        } else if decoder.finished()? && drained {
            if !decoder.pending.is_empty() {
                return Err("FFmpeg lieferte einen unvollständigen PCM-Frame.".into());
            }
            if !timeline.has_frames() {
                return Err("Die Audioquelle enthält keinen abspielbaren Abschnitt.".into());
            }
            return Ok(());
        } else if drained && last_input.elapsed() >= STALL {
            return Err("FFmpeg liefert keine weiteren Audiodaten.".into());
        }

        match inbox.recv_timeout(POLL) {
            Ok(Control::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                drop(device);
                return Ok(());
            }
            Ok(Control::Position(reply)) => {
                let result = device
                    .seconds()
                    .map(|seconds| Some(timeline.audio_time(seconds).min(duration)));
                let _ = reply.send(result.clone());
                result?;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

struct ComThread;

impl ComThread {
    fn initialize() -> Result<Self, String> {
        // Der dedizierte Thread hat vor dem Start noch kein COM-Apartment.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|error| format!("COM für Wiedergabe konnte nicht starten: {error}"))?;
        Ok(Self)
    }
}

impl Drop for ComThread {
    fn drop(&mut self) {
        // Alle auf dem Thread erzeugten Audioobjekte sind bereits freigegeben.
        unsafe { CoUninitialize() };
    }
}

struct AudioDevice {
    client: IAudioClient,
    clock: IAudioClock,
    render: IAudioRenderClient,
    frequency: u64,
    capacity: u32,
    running: bool,
}

impl AudioDevice {
    fn open() -> Result<Self, String> {
        // Alle Schnittstellen verbleiben im COM-Apartment des Wiedergabethreads.
        unsafe {
            Self::open_audio()
                .map_err(|error| format!("Standard-Audiogerät ist nicht verfügbar: {error}"))
        }
    }

    unsafe fn open_audio() -> windows::core::Result<Self> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoint = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let client: IAudioClient = endpoint.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * FRAME_BYTES as u32,
            nBlockAlign: FRAME_BYTES as u16,
            wBitsPerSample: SAMPLE_BYTES * 8,
            cbSize: 0,
        };
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            1_000_000,
            0,
            &format,
            None,
        )?;
        let render = client.GetService()?;
        let clock: IAudioClock = client.GetService()?;
        let frequency = clock.GetFrequency()?;
        let capacity = client.GetBufferSize()?;
        if frequency == 0 || capacity == 0 {
            return Err(windows::core::Error::from_hresult(HRESULT(
                0x8000_4005_u32 as i32,
            )));
        }
        Ok(Self {
            client,
            clock,
            render,
            frequency,
            capacity,
            running: false,
        })
    }

    fn padding(&self) -> Result<u32, String> {
        unsafe { self.client.GetCurrentPadding() }.map_err(audio_error)
    }

    fn seconds(&self) -> Result<f64, String> {
        if !self.running {
            return Ok(0.0);
        }
        let mut ticks = 0;
        unsafe { self.clock.GetPosition(&mut ticks, None) }.map_err(audio_error)?;
        Ok(ticks as f64 / self.frequency as f64)
    }

    fn write(&self, bytes: &[u8], frames: u32) -> Result<(), String> {
        debug_assert_eq!(bytes.len(), frames as usize * FRAME_BYTES);
        // Der Aufrufer begrenzt Frames auf die gemeldete freie Puffergröße.
        unsafe {
            let buffer = self.render.GetBuffer(frames).map_err(audio_error)?;
            if buffer.is_null() {
                self.render.ReleaseBuffer(0, 0).map_err(audio_error)?;
                return Err("Audiogerät lieferte keinen Wiedergabepuffer.".into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
            self.render.ReleaseBuffer(frames, 0).map_err(audio_error)
        }
    }

    fn start(&mut self) -> Result<(), String> {
        unsafe { self.client.Start() }.map_err(audio_error)?;
        self.running = true;
        Ok(())
    }

    fn reset(&mut self) -> Result<(), String> {
        unsafe { self.client.Stop() }.map_err(audio_error)?;
        self.running = false;
        unsafe { self.client.Reset() }.map_err(audio_error)
    }
}

impl Drop for AudioDevice {
    fn drop(&mut self) {
        if self.running {
            let _ = unsafe { self.client.Stop() };
        }
    }
}

fn audio_error(error: windows::core::Error) -> String {
    format!("Wiedergabe am Audiogerät fehlgeschlagen: {error}")
}

struct Decoder {
    child: Child,
    stdout: Option<ChildStdout>,
    stderr: Option<ChildStderr>,
    pending: Vec<u8>,
    diagnostics: Vec<u8>,
}

impl Decoder {
    fn start(mut command: Command) -> Result<Self, String> {
        let mut child = command
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("FFmpeg für Wiedergabe konnte nicht starten: {error}"))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        Ok(Self {
            child,
            stdout,
            stderr,
            pending: Vec::new(),
            diagnostics: Vec::new(),
        })
    }

    fn read_audio(&mut self, maximum: usize) -> Result<(), String> {
        let mut buffer = [0; 16 * 1024];
        let count = buffer.len().min(maximum.saturating_sub(self.pending.len()));
        if count > 0 {
            if let Some(size) = read_available(&mut self.stdout, &mut buffer[..count])? {
                self.pending.extend_from_slice(&buffer[..size]);
            }
        }
        Ok(())
    }

    fn read_diagnostics(&mut self) -> Result<(), String> {
        let mut buffer = [0; 8 * 1024];
        if let Some(count) = read_available(&mut self.stderr, &mut buffer)? {
            let remaining = buffer.len().saturating_sub(self.diagnostics.len());
            self.diagnostics
                .extend_from_slice(&buffer[..count.min(remaining)]);
        }
        Ok(())
    }

    fn finished(&mut self) -> Result<bool, String> {
        if self.stdout.is_some() {
            return Ok(false);
        }
        let status = self.child.try_wait().map_err(|error| error.to_string())?;
        match status {
            Some(status) if status.success() => Ok(true),
            Some(status) => {
                self.read_diagnostics()?;
                let detail = String::from_utf8_lossy(&self.diagnostics);
                Err(format!(
                    "FFmpeg-Wiedergabe fehlgeschlagen ({status}): {}",
                    detail.trim()
                ))
            }
            None => Ok(false),
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // FFmpeg arbeitet direkt in diesem Kindprozess. Beim Stopp darf weder
        // eine volle Pipe noch eine gerade blockierte Quellenlesung warten.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_available<T: Read + AsRawHandle>(
    pipe: &mut Option<T>,
    buffer: &mut [u8],
) -> Result<Option<usize>, String> {
    let Some(reader) = pipe.as_mut() else {
        return Ok(None);
    };
    let mut available = 0;
    // Die Pipe hat genau einen Leser. Ein Read mit höchstens der gemeldeten
    // Bytezahl blockiert den Wiedergabethread dadurch nicht.
    let result = unsafe {
        PeekNamedPipe(
            HANDLE(reader.as_raw_handle()),
            None,
            0,
            None,
            Some(&mut available),
            None,
        )
    };
    match result {
        Ok(()) if available == 0 => Ok(Some(0)),
        Ok(()) => {
            let count = buffer.len().min(available as usize);
            match reader.read(&mut buffer[..count]) {
                Ok(0) => {
                    *pipe = None;
                    Ok(None)
                }
                Ok(size) => Ok(Some(size)),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(Some(0)),
                Err(error) => Err(format!(
                    "FFmpeg-Ausgabe konnte nicht gelesen werden: {error}"
                )),
            }
        }
        Err(error)
            if error.code() == HRESULT::from_win32(ERROR_BROKEN_PIPE.0)
                || error.code() == HRESULT::from_win32(ERROR_NO_DATA.0) =>
        {
            *pipe = None;
            Ok(None)
        }
        Err(error) => Err(format!(
            "FFmpeg-Ausgabe konnte nicht gelesen werden: {error}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_can_be_moved_between_host_threads() {
        fn assert_send<T: Send>() {}
        assert_send::<Player>();
    }

    #[test]
    #[ignore = "Für einen Windows-Prüflauf ohne aktives Ausgabegerät"]
    fn absent_audio_endpoint_fails_before_launching_ffmpeg() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("Quelle.m4b");
        std::fs::write(&source, b"").unwrap();
        let result = Player::start(temp.path(), &source, 0.0, 1.0);
        let Err(error) = result else {
            panic!("Wiedergabe ohne Ausgabegerät wurde zugelassen");
        };
        assert!(error.contains("Standard-Audiogerät"), "{error}");
    }

    #[test]
    #[ignore = "Für Windows mit Ausgabegerät und HBK_TEST_TOOLS"]
    fn audio_endpoint_reports_position_and_ends() {
        let tools = std::env::var_os("HBK_TEST_TOOLS").expect("FFmpeg-Ordner setzen");
        let tools = Path::new(&tools);
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("Wiedergabe.m4b");
        assert!(Command::new(tools.join("ffmpeg.exe"))
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=44100:cl=mono:d=2",
                "-c:a",
                "aac",
                "-f",
                "mp4",
            ])
            .arg(&source)
            .stdin(Stdio::null())
            .status()
            .unwrap()
            .success());

        let player = Player::start(tools, &source, 0.4, 0.8).unwrap();
        let started = Instant::now();
        let mut previous = 0.0;
        loop {
            let Some(position) = player.position().unwrap() else {
                break;
            };
            assert!(position >= previous && position <= 0.8, "{position}");
            previous = position;
            assert!(started.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(10));
        }
        assert!(previous > 0.5, "{previous}");
        let player = Player::start(tools, &source, 0.4, 1.2).unwrap();
        let before_stop = Instant::now();
        drop(player);
        assert!(before_stop.elapsed() < Duration::from_secs(1));
    }
}
