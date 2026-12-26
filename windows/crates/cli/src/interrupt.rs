use std::io;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

pub static CANCELLED: AtomicBool = AtomicBool::new(false);
static SIGNAL: AtomicI32 = AtomicI32::new(0);

fn record(signal: i32) {
    // Der erste Abbruch bestimmt den Exitcode. Beide Stores sind in einem
    // Signalhandler zulässig und der Medienkern liest dieselbe Abbruchmarke.
    let _ = SIGNAL.compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst);
    CANCELLED.store(true, Ordering::SeqCst);
}

pub fn signal() -> Option<(i32, &'static str)> {
    match SIGNAL.load(Ordering::SeqCst) {
        2 => Some((130, "SIGINT")),
        15 => Some((143, "SIGTERM")),
        _ => None,
    }
}

#[cfg(windows)]
pub fn install() -> Result<(), io::Error> {
    use windows_sys::Win32::System::Console::{
        SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT,
    };

    unsafe extern "system" fn handler(event: u32) -> i32 {
        if matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
            record(2);
            1
        } else {
            0
        }
    }

    // Der Handler hat statische Lebensdauer und greift nur auf Atomics zu.
    if unsafe { SetConsoleCtrlHandler(Some(handler), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
pub fn install() -> Result<(), io::Error> {
    extern "C" fn handler(signal: libc::c_int) {
        record(signal);
    }
    // sigaction verhindert, dass die C-Laufzeit je nach Plattform den
    // Handler nach dem ersten Signal wieder entfernt.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handler as *const () as usize;
        libc::sigemptyset(&mut action.sa_mask);
        for signal in [libc::SIGINT, libc::SIGTERM] {
            if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}
