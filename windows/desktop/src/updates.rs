use crate::{Host, Result, Shared, VERSION};
use hbk_update::Config;
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Manager;
use tauri::WebviewWindow;

pub fn check(window: &WebviewWindow, host: &Host, session: &Shared, automatic: bool) -> Result<()> {
    if !hbk_update::runs_from_installation() {
        return Ok(());
    }
    let mut prefs = host.prefs.lock().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if automatic && (!prefs.automatic_updates || now.saturating_sub(prefs.last_check) < 86400) {
        return Ok(());
    }
    let Some(config) = Config::embedded()? else {
        if !automatic {
            session.lock().unwrap().update = json!({"status":"unconfigured"});
        }
        return Ok(());
    };
    prefs.last_check = now;
    prefs.save()?;
    let skipped = prefs.skipped.clone();
    let mut s = session.lock().unwrap();
    s.offer = None;
    s.check_id += 1;
    let id = s.check_id;
    if !automatic {
        s.update = json!({"status":"checking"});
    }
    drop(s);
    let session = session.clone();
    let window = window.clone();
    std::thread::spawn(move || {
        let result = config.check(VERSION);
        let mut s = session.lock().unwrap();
        if s.check_id != id {
            return;
        }
        s.update = match result {
            Ok(Some(offer)) if !automatic || offer.version() != skipped => {
                let value = json!({"status":"available","version":offer.version(),"notes":offer.notes(),"bytes":offer.size(),
                    "message":"Zur Installation werden alle Fenster geschlossen und die Anwendung neu gestartet."});
                s.offer = Some(offer);
                value
            }
            _ if automatic => Value::Null,
            Ok(_) => json!({"status":"current"}),
            Err(e) => json!({"status":"error","message":e}),
        };
        s.emit(&window);
    });
    Ok(())
}

pub fn install(window: &WebviewWindow, host: &Host, current: &Shared) -> Result<()> {
    let mut exiting = host
        .exiting
        .try_write()
        .map_err(|_| "Bitte zuerst die laufenden Aktionen beenden.")?;
    if *exiting {
        return Err("Das Update läuft bereits.".into());
    }
    for session in host.sessions.lock().unwrap().values() {
        let s = session.lock().unwrap();
        if !s.loaded
            || s.dirty
            || s.operation.is_some()
            || s.playback.is_some()
            || !s.preview.is_null()
            || !s.candidates.is_null()
        {
            return Err(
                "Bitte zuvor alle Projekte speichern und laufende Vorgänge beenden.".into(),
            );
        }
    }
    let s = current.lock().unwrap();
    let offer = s
        .offer
        .as_ref()
        .ok_or("Bitte erneut nach Updates suchen.")?;
    Config::embedded()?
        .ok_or("Kein Updatekanal.")?
        .handoff(offer)?;
    *exiting = true;
    drop(s);
    window.app_handle().exit(0);
    Ok(())
}
