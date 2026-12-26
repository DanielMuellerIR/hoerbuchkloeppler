use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

pub(super) trait Pipe: Read + AsRawFd {}
impl<T: Read + AsRawFd> Pipe for T {}

pub(super) fn prepare_pipe(pipe: &impl Pipe) -> io::Result<()> {
    let fd = pipe.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn read_ready(pipe: &mut impl Pipe, buffer: &mut [u8]) -> io::Result<usize> {
    pipe.read(buffer)
}

pub(super) struct Tree {
    pub(super) child: Child,
    stopped: bool,
}

impl Tree {
    pub(super) fn start(command: &mut Command) -> io::Result<Self> {
        Ok(Self {
            child: command.process_group(0).spawn()?,
            stopped: false,
        })
    }

    pub(super) fn exited(&mut self) -> io::Result<bool> {
        // Das Kind bis zum Gruppensignal nicht abholen. So bleibt seine PID reserviert.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                self.child.id(),
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result == -1 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                return Ok(false);
            }
            return Err(error);
        }
        #[cfg(target_os = "macos")]
        let pid = info.si_pid;
        #[cfg(target_os = "linux")]
        let pid = unsafe { info.si_pid() };
        Ok(pid != 0)
    }

    pub(super) fn stop(&mut self) {
        if !self.stopped {
            unsafe { libc::kill(-(self.child.id() as i32), libc::SIGKILL) };
            self.stopped = true;
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.stop();
        let _ = self.child.wait();
    }
}
