#![cfg_attr(windows, windows_subsystem = "windows")]
mod actions;
mod caption;
mod edit;
mod handoff;
mod jobs;
mod preview;
mod session;
mod updates;

use serde_json::{json, Value};
use session::{Preferences, Session, Shared};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

type Result<T> = std::result::Result<T, String>;
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Host {
    sessions: Mutex<HashMap<String, Shared>>,
    prefs: Mutex<Preferences>,
    tools: Value,
    focused: Mutex<String>,
    // Die Übergabe an den Installer darf keine begonnene Aktion überholen.
    exiting: RwLock<bool>,
}

impl Host {
    fn session(&self, label: &str) -> Result<Shared> {
        self.sessions
            .lock()
            .unwrap()
            .get(label)
            .cloned()
            .ok_or_else(|| "Das Fenster wurde geschlossen.".into())
    }
    fn create(&self, label: String, paths: Vec<PathBuf>) {
        let s = Session::new(&self.prefs.lock().unwrap(), &self.tools, paths);
        self.sessions.lock().unwrap().insert(label, s);
    }
}
fn new_window(app: &AppHandle, paths: Vec<PathBuf>) -> Result<()> {
    let host = app.state::<Host>();
    let mut config = app.config().app.windows[0].clone();
    config.label = format!("book-{}", uuid::Uuid::new_v4());
    host.create(config.label.clone(), paths);
    let result = WebviewWindowBuilder::from_config(app, &config).and_then(|b| b.build());
    #[cfg(windows)]
    if let Ok(window) = &result {
        let _ = caption::native::install(window);
    }
    if let Err(e) = result {
        host.sessions.lock().unwrap().remove(&config.label);
        return Err(e.to_string());
    }
    Ok(())
}

fn confirm(window: &WebviewWindow, message: &str) -> bool {
    window
        .dialog()
        .message(message)
        .parent(window)
        .title("Hörbuchklöppler")
        .buttons(MessageDialogButtons::OkCancel)
        .blocking_show()
}

#[tauri::command]
async fn dispatch(window: WebviewWindow, request: Value) -> Result<Value> {
    tauri::async_runtime::spawn_blocking(move || {
        let host = window.state::<Host>();
        let session = host.session(window.label())?;
        let action = request["action"]
            .as_str()
            .ok_or("Fehlende Aktion.")?
            .to_owned();
        if matches!(action.as_str(), "installUpdate" | "restartForUpdate") {
            updates::install(&window, &host, &session)?;
            return Ok(Value::Null);
        }
        let exiting = host.exiting.read().unwrap();
        if *exiting {
            return Err("Die Anwendung wird beendet.".into());
        }
        if action == "confirmClose" {
            let s = session.lock().unwrap();
            if s.operation.is_some() {
                return Err("Bitte den laufenden Vorgang abschließen oder abbrechen.".into());
            }
            let dirty = s.dirty;
            drop(s);
            if !dirty
                || confirm(
                    &window,
                    "Fenster schließen und ungespeicherte Änderungen verwerfen?",
                )
            {
                // Die WebView hat ihre Eingaben bestätigt. Ein zweites
                // CloseRequested könnte den eigenen Auftrag erneut einreihen.
                if session.lock().unwrap().operation.is_none() {
                    window.destroy().map_err(|error| error.to_string())?;
                    return Ok(Value::Null);
                }
            }
        } else {
            actions::execute(&window, &host, &session, &action, request)?;
        }
        let state = session.lock().unwrap().state();
        Ok(state)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn window_event(window: &tauri::Window, event: &WindowEvent) {
    let Some(host) = window.try_state::<Host>() else {
        return;
    };
    match event {
        WindowEvent::Focused(true) => *host.focused.lock().unwrap() = window.label().to_string(),
        WindowEvent::Destroyed => {
            let removed = host.sessions.lock().unwrap().remove(window.label());
            if let Some(session) = removed {
                // Der Positions-Thread hält die Sitzung selbst noch am Leben.
                // Player und dessen Prozessbaum hier explizit freigeben.
                std::thread::spawn(move || {
                    let mut state = session.lock().unwrap();
                    state.stop();
                    state.cancel();
                });
            }
        }
        WindowEvent::CloseRequested { api, .. } => {
            let Ok(session) = host.session(window.label()) else {
                return;
            };
            // Auch Alt+F4 muss zuerst noch nicht bestätigte Textfelder und
            // ausstehende Aktionen der WebView übernehmen.
            if let Ok(s) = session.try_lock() {
                if !s.loaded {
                    return;
                }
            }
            api.prevent_close();
            let _ = window.emit_to(window.label(), "request-close", ());
        }
        _ => {}
    }
}

fn paths(args: impl Iterator<Item = std::ffi::OsString>, cwd: &Path) -> Vec<PathBuf> {
    args.filter(|a| !a.to_string_lossy().starts_with('-'))
        .map(|a| cwd.join(a))
        .collect()
}

fn tools() -> Value {
    let check = |name: &str, flag: &str| -> Result<String> {
        // Zur FFmpeg-Anzeige gehört auch der für Import und Vorschau nötige FFprobe.
        if name == "ffmpeg" {
            hbk_import::locate_tool("ffprobe")?;
        }
        let tool = hbk_import::locate_tool(name)?;
        let out = hbk_platform::run(
            std::process::Command::new(tool).arg(flag),
            &std::sync::atomic::AtomicBool::new(false),
            std::time::Duration::from_secs(5),
            256 * 1024,
        )?;
        if !out.status.success() {
            return Err(format!("{name} konnte nicht starten."));
        }
        let detail = String::from_utf8_lossy(&out.stdout);
        let version = if name == "ffmpeg" {
            detail.split_whitespace().nth(2)
        } else {
            detail
                .lines()
                .find_map(|s| s.split_once(" - ").map(|(_, version)| version))
        };
        Ok(format!("OK ({})", version.unwrap_or("verfügbar")))
    };
    let status = |result: Result<String>| json!({"available":result.is_ok(),"text":result.unwrap_or_else(|e|e)});
    json!({"ffmpeg":status(check("ffmpeg","-version")),"mediaInfo":status(check("mediainfo","--Version"))})
}

// Beim Öffnen aus dem Explorer einzelne Projekte getrennt halten.
// Audio landet im zuletzt aktiven verfügbaren Buch.
fn forward(app: &AppHandle, paths: Vec<PathBuf>) -> Result<()> {
    let host = app.state::<Host>();
    let exiting = host.exiting.read().unwrap();
    if *exiting {
        return Err("Die Anwendung wird beendet.".into());
    }
    if !paths.is_empty() && !paths.iter().any(|p| session::is_project(p)) {
        let label = host.focused.lock().unwrap().clone();
        if let (Ok(shared), Some(window)) = (host.session(&label), app.get_webview_window(&label)) {
            let available = {
                let s = shared.lock().unwrap();
                s.loaded && s.operation.is_none() && s.preview.is_null() && s.conversion.is_null()
            };
            if available {
                let _ = window.unminimize();
                let _ = window.set_focus();
                jobs::load(shared.clone(), window.clone(), paths)?;
                shared.lock().unwrap().emit(&window);
                return Ok(());
            }
        }
    }
    new_window(app, paths)
}

fn run() -> Result<()> {
    let _guard = hbk_update::RunGuard::for_current_exe()?;
    let initial = paths(
        std::env::args_os().skip(1),
        &std::env::current_dir().map_err(|e| e.to_string())?,
    );
    let context = tauri::generate_context!();
    #[cfg(windows)]
    let context = {
        let mut context = context;
        context.config_mut().app.windows[0].decorations = false;
        context
    };
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            let paths = paths(args.into_iter().skip(1).map(Into::into), Path::new(&cwd));
            let app = app.clone();
            std::thread::spawn(move || {
                if let Err(error) = forward(&app, paths) {
                    hbk_update::show_error(&error);
                }
            });
        }))
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![dispatch, caption::caption])
        .on_window_event(window_event)
        .setup(move |app| {
            let folder = app.path().app_local_data_dir()?;
            #[cfg(debug_assertions)]
            let folder = std::env::var_os("HBK_TEST_PROFILE")
                .map(PathBuf::from)
                .unwrap_or(folder);
            let mut capabilities = tools();
            capabilities["updatesSupported"] = json!(hbk_update::runs_from_installation());
            let host = Host {
                sessions: Mutex::default(),
                prefs: Mutex::new(Preferences::load(folder.join("settings.json"))),
                tools: capabilities,
                focused: Mutex::new("main".into()),
                exiting: RwLock::new(false),
            };
            host.create("main".into(), initial);
            app.manage(host);
            #[cfg(windows)]
            if let Some(window) = app.get_webview_window("main") {
                let _ = caption::native::install(&window);
            }
            #[cfg(debug_assertions)]
            if std::env::var_os("HBK_TEST_PROFILE").is_some()
                && std::env::var_os("HBK_TEST_DARK").is_some()
            {
                if let Some(window) = app.get_webview_window("main") {
                    window.set_theme(Some(tauri::Theme::Dark))?;
                }
            }
            Ok(())
        })
        .run(context)
        .map_err(|e| e.to_string())
}

fn main() {
    match std::env::args_os()
        .nth(1)
        .and_then(|a| a.into_string().ok())
        .as_deref()
    {
        Some("--hbk-install-health") => {
            #[cfg(target_os = "linux")]
            if !Path::new("/usr/bin/paplay").is_file() {
                eprintln!("Für die Wiedergabe fehlt paplay (pulseaudio-utils).");
                std::process::exit(1);
            }
            if let Err(error) = tauri::webview_version()
                .map_err(|e| e.to_string())
                .and_then(|_| hbk_import::health())
            {
                eprintln!("{error}");
                std::process::exit(1);
            }
            println!("HBK-HEALTH {VERSION}");
        }
        Some("--version") => println!("Hörbuchklöppler {VERSION}"),
        _ => {
            if let Err(error) = run() {
                hbk_update::show_error(&error);
                std::process::exit(1);
            }
        }
    }
}
