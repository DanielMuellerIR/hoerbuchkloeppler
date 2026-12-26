use std::io::{self, Read};
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
#[cfg(windows)]
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
#[cfg(windows)]
use windows::core::HRESULT;
#[cfg(windows)]
use windows::Win32::Foundation::{ERROR_BROKEN_PIPE, ERROR_NO_DATA, HANDLE};
#[cfg(windows)]
use windows::Win32::System::Pipes::PeekNamedPipe;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) struct Decoder {
    child: Child,
    stdout: Option<ChildStdout>,
    stderr: Option<ChildStderr>,
    pub(crate) pending: Vec<u8>,
    diagnostics: Vec<u8>,
}

impl Decoder {
    pub(crate) fn start(mut command: Command) -> Result<Self, String> {
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("FFmpeg für Wiedergabe konnte nicht starten: {error}"))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let decoder = Self {
            child,
            stdout,
            stderr,
            pending: Vec::new(),
            diagnostics: Vec::new(),
        };
        #[cfg(target_os = "linux")]
        {
            prepare_pipe(decoder.stdout.as_ref().expect("Stdout ist eine Pipe"))
                .and_then(|()| prepare_pipe(decoder.stderr.as_ref().expect("Stderr ist eine Pipe")))
                .map_err(|error| {
                    format!("FFmpeg-Ausgabe konnte nicht vorbereitet werden: {error}")
                })?;
        }
        Ok(decoder)
    }

    pub(crate) fn read_audio(&mut self, maximum: usize) -> Result<(), String> {
        let mut buffer = [0; 16 * 1024];
        let count = buffer.len().min(maximum.saturating_sub(self.pending.len()));
        if count > 0 {
            if let Some(size) = read_available(&mut self.stdout, &mut buffer[..count])? {
                self.pending.extend_from_slice(&buffer[..size]);
            }
        }
        Ok(())
    }

    pub(crate) fn read_diagnostics(&mut self) -> Result<(), String> {
        let mut buffer = [0; 8 * 1024];
        if let Some(count) = read_available(&mut self.stderr, &mut buffer)? {
            let remaining = buffer.len().saturating_sub(self.diagnostics.len());
            self.diagnostics
                .extend_from_slice(&buffer[..count.min(remaining)]);
        }
        Ok(())
    }

    pub(crate) fn finished(&mut self) -> Result<bool, String> {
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

#[cfg(windows)]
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

#[cfg(target_os = "linux")]
pub(crate) fn prepare_pipe(pipe: &impl AsRawFd) -> io::Result<()> {
    let fd = pipe.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn read_available<T: Read>(
    pipe: &mut Option<T>,
    buffer: &mut [u8],
) -> Result<Option<usize>, String> {
    let Some(reader) = pipe.as_mut() else {
        return Ok(None);
    };
    match reader.read(buffer) {
        Ok(0) => {
            *pipe = None;
            Ok(None)
        }
        Ok(size) => Ok(Some(size)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(Some(0))
        }
        Err(error) => Err(format!(
            "FFmpeg-Ausgabe konnte nicht gelesen werden: {error}"
        )),
    }
}
