#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = hbk_update::current_directory()
        .and_then(|root| hbk_update::install::launch(&root, hbk_update::GUI, &args));
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            hbk_update::show_error(&error);
            std::process::exit(1);
        }
    }
}
