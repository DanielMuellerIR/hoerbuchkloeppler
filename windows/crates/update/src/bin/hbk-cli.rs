#[cfg(windows)]
fn wait_for_cli_on_interrupt() {
    use windows_sys::Win32::System::Console::{
        SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT,
    };
    unsafe extern "system" fn wait(event: u32) -> i32 {
        i32::from(matches!(event, CTRL_BREAK_EVENT | CTRL_C_EVENT))
    }
    // Beide Prozesse teilen sich die Konsole. Die CLI bereinigt nach einem
    // Abbruch ihre Jobs und liefert 130. Der Starter wartet auf diesen Status.
    // Ein eigener Handler lässt den Kindprozess weiterhin Strg+C empfangen.
    unsafe {
        SetConsoleCtrlHandler(Some(wait), 1);
    }
}

fn main() {
    #[cfg(windows)]
    wait_for_cli_on_interrupt();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = hbk_update::current_directory()
        .and_then(|root| hbk_update::install::launch(&root, hbk_update::CLI, &args));
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
