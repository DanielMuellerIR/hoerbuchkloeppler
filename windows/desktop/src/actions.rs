use crate::{
    confirm, handoff, jobs, new_window, session::*, updates, Host, Result, Shared, WebviewWindow,
};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use tauri::Manager;
use tauri_plugin_dialog::{DialogExt, FilePath};

fn path(file: FilePath) -> Result<PathBuf> {
    file.into_path().map_err(|e| e.to_string())
}

fn choose(window: &WebviewWindow, project: bool, name: &str) -> Result<Option<PathBuf>> {
    let (label, extension) = if project {
        ("Hörbuchprojekt", "hkproject")
    } else {
        ("Hörbuch", "m4b")
    };
    let selected = window
        .dialog()
        .file()
        .set_parent(window)
        .add_filter(label, &[extension])
        .set_file_name(format!("{}.{}", hbk_import::safe_name(name), extension))
        .blocking_save_file();
    let Some(file) = selected else {
        return Ok(None);
    };
    let mut output = path(file)?;
    if output.extension().is_none() {
        output.set_extension(extension);
        if project
            && output.exists()
            && !confirm(window, &format!("{} wirklich ersetzen?", output.display()))
        {
            return Ok(None);
        }
    }
    if !output
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
    {
        return Err(format!(
            "Bitte einen Dateinamen mit der Endung .{extension} verwenden."
        ));
    }
    Ok(Some(output))
}

fn save(window: &WebviewWindow, shared: &Shared, save_as: bool) -> Result<()> {
    let (original, name) = {
        let s = shared.lock().unwrap();
        (s.project.clone(), s.book.metadata.title.clone())
    };
    let output = match original {
        Some(p) if !save_as => p,
        _ => match choose(window, true, &name)? {
            Some(p) => p,
            None => return Ok(()),
        },
    };
    let mut s = shared.lock().unwrap();
    let revision = if s.project.as_ref() == Some(&output) {
        s.project_revision.clone()
    } else {
        hbk_book::Book::revision(&output)?
    };
    s.project_revision = Some(s.book.save_revision(&output, revision.as_deref())?);
    s.project = Some(output);
    s.dirty = false;
    Ok(())
}

fn file_info(shared: &Shared, id: &str) -> Result<()> {
    let source = shared
        .lock()
        .unwrap()
        .book
        .chapters
        .iter()
        .find(|c| c.id == id)
        .ok_or("Das Kapitel fehlt.")?
        .read_source
        .clone();
    let tool = hbk_import::program(&hbk_import::tools_dir()?, "mediainfo");
    let output = hbk_platform::run(
        Command::new(tool).arg("--Language=de").arg(source),
        &AtomicBool::new(false),
        Duration::from_secs(25),
        2 * 1024 * 1024,
    )?;
    if !output.status.success() {
        return Err("Die Datei konnte nicht gelesen werden.".into());
    }
    shared.lock().unwrap().file_info =
        json!({"id":id,"loading":false,"text":String::from_utf8_lossy(&output.stdout)});
    Ok(())
}

fn cover(s: &mut Session, source: Option<PathBuf>) -> Result<()> {
    let data = source.as_deref().map(hbk_import::cover).transpose()?;
    s.thumbnail = thumbnail(data.as_deref())?;
    s.book.cover = data;
    s.book.cover_suppressed = source.is_none();
    s.cover_path = source;
    s.dirty = true;
    Ok(())
}

pub fn execute(
    w: &WebviewWindow,
    host: &Host,
    shared: &Shared,
    action: &str,
    request: Value,
) -> Result<()> {
    let field = |key: &str| {
        request[key]
            .as_str()
            .ok_or_else(|| format!("Fehlende Angabe: {key}"))
    };
    let lock = || shared.lock().unwrap();
    if lock().operation.is_some()
        && !matches!(
            action,
            "getState"
                | "cancelImport"
                | "cancelExport"
                | "cancelWork"
                | "dismissAlert"
                | "copyText"
        )
    {
        return Err("Es läuft bereits ein Vorgang.".into());
    }
    if !lock().preview.is_null()
        && !matches!(
            action,
            "getState" | "startExport" | "dismissOutputPreview" | "dismissAlert"
        )
    {
        return Err("Bitte zuerst die Ausgabevorschau schließen.".into());
    }
    match action {
        "getState" => {
            let mut s = lock();
            if !s.loaded {
                s.loaded = true;
                let paths = std::mem::take(&mut s.initial);
                drop(s);
                if w.label() == "main" {
                    hbk_update::signal_gui_ready()?;
                    if let Err(e) = updates::check(w, host, shared, true) {
                        lock().failure(e);
                    }
                }
                jobs::load(shared.clone(), w.clone(), paths)?;
            }
        }
        "newWindow" => new_window(w.app_handle(), Vec::new())?,
        "openProject" => {
            let file = match request["path"].as_str() {
                Some(p) => PathBuf::from(p),
                None => match w
                    .dialog()
                    .file()
                    .set_parent(w)
                    .add_filter("Hörbuchprojekt", &["hkproject"])
                    .blocking_pick_file()
                {
                    Some(f) => path(f)?,
                    None => return Ok(()),
                },
            };
            if !is_project(&file) {
                return Err("Bitte ein Hörbuchprojekt wählen.".into());
            }
            let dirty = lock().dirty;
            if !dirty
                || confirm(
                    w,
                    "Ungespeicherte Änderungen verwerfen und das Projekt öffnen?",
                )
            {
                jobs::load(shared.clone(), w.clone(), vec![file])?;
            }
        }
        "saveProject" | "saveProjectAs" => save(w, shared, action == "saveProjectAs")?,
        "importFolders" | "importFiles" | "importPaths" => {
            let files: Vec<PathBuf> = if action == "importPaths" {
                serde_json::from_value(request["paths"].clone()).map_err(|e| e.to_string())?
            } else {
                let dialog = w.dialog().file().set_parent(w);
                let files = if action == "importFolders" {
                    dialog.blocking_pick_folders()
                } else {
                    dialog
                        .add_filter("Audio", &["mp3", "m4a", "m4b", "mp4", "wav", "flac"])
                        .blocking_pick_files()
                };
                files
                    .unwrap_or_default()
                    .into_iter()
                    .map(path)
                    .collect::<Result<_>>()?
            };
            if files.iter().any(|p| is_project(p)) {
                return Err("Projekte bitte einzeln öffnen.".into());
            }
            jobs::load(shared.clone(), w.clone(), files)?;
        }
        "cancelImport" | "cancelExport" | "cancelWork" => lock().cancel(),
        "chooseCover" => {
            if let Some(file) = w
                .dialog()
                .file()
                .set_parent(w)
                .add_filter("Cover", &["jpg", "jpeg", "png"])
                .blocking_pick_file()
            {
                cover(&mut lock(), Some(path(file)?))?;
            }
        }
        "setCoverPath" => cover(&mut lock(), Some(field("path")?.into()))?,
        "removeCover" => cover(&mut lock(), None)?,
        "markDirty" => lock().dirty = true,
        "setMetadata" => {
            let mut s = lock();
            let m = &mut s.book.metadata;
            let target = match field("field")? {
                "title" => &mut m.title,
                "author" => &mut m.author,
                "genre" => &mut m.genre,
                "series" => &mut m.series,
                "volumeNumber" => &mut m.volume_number,
                "language" => &mut m.language,
                "narrator" => &mut m.narrator,
                _ => return Err("Unbekanntes Metadatenfeld.".into()),
            };
            let value = field("value")?;
            if *target != value {
                *target = value.into();
                s.dirty = true;
            }
        }
        "dismissCandidates" => lock().candidates = Value::Null,
        "togglePlayback" | "seekPlayback" => {
            let seek = if action == "seekPlayback" {
                Some(request["position"].as_f64().ok_or("Fehlende Zeit.")?)
            } else {
                None
            };
            jobs::play(shared.clone(), w.clone(), field("id")?.into(), seek)?;
        }
        "stopPlayback" => lock().stop(),
        "showFileInfo" => file_info(shared, field("id")?)?,
        "setSettings" => {
            let settings = &request["settings"];
            let mut prefs = host.prefs.lock().unwrap();
            prefs.audio = serde_json::from_value(settings.clone()).map_err(|e| e.to_string())?;
            prefs.automatic_updates = settings["automaticUpdates"].as_bool().unwrap_or_default();
            prefs.save()?;
            let mut s = lock();
            if s.book.settings != prefs.audio {
                s.book.settings = prefs.audio.clone();
                if s.project.is_some() || !s.book.chapters.is_empty() {
                    s.dirty = true;
                }
            }
            s.automatic = prefs.automatic_updates;
        }
        "prepareExport" => {
            let name = lock().book.metadata.title.clone();
            if let Some(output) = choose(w, false, &name)? {
                jobs::prepare(shared.clone(), w.clone(), output)?;
            }
        }
        "startExport" => {
            if lock().targets.iter().any(|t| t.exists()) && request["confirmed"] != true {
                return Err("Überschreiben wurde nicht bestätigt.".into());
            }
            jobs::export(shared.clone(), w.clone())?;
        }
        "dismissOutputPreview" => {
            let mut s = lock();
            s.preview = Value::Null;
            s.targets.clear();
        }
        "dismissConversion" => lock().conversion = Value::Null,
        "revealOutput" => {
            let file = field("path")?;
            if !lock().conversion["outputs"]
                .as_array()
                .is_some_and(|paths| paths.iter().any(|p| p == file))
            {
                return Err("Kein erzeugtes Hörbuch.".into());
            }
            #[cfg(target_os = "linux")]
            {
                let folder = std::path::Path::new(file)
                    .parent()
                    .ok_or("Kein Zielordner.")?
                    .canonicalize()
                    .map_err(|e| e.to_string())?;
                let mut child = Command::new("/usr/bin/xdg-open")
                    .arg(folder)
                    .spawn()
                    .map_err(|e| e.to_string())?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            #[cfg(not(target_os = "linux"))]
            {
                let root = std::env::var_os("SystemRoot").ok_or("Windows-Verzeichnis fehlt.")?;
                Command::new(PathBuf::from(root).join("explorer.exe"))
                    .arg(format!("/select,{file}"))
                    .spawn()
                    .map_err(|e| e.to_string())?;
            }
        }
        "copyText" => {
            let text = field("text")?.to_owned();
            handoff::copy_text(text)?;
        }
        "openCLI" => {
            let s = lock();
            if !s.can_handoff() {
                return Err("Dafür ist ein unveränderter Ordnerimport erforderlich.".into());
            }
            handoff::open(
                &s.book,
                s.folder.as_deref().unwrap(),
                s.cover_path.as_deref(),
            )?;
        }
        "checkUpdates" => updates::check(w, host, shared, false)?,
        "dismissUpdate" | "skipUpdate" => {
            let mut prefs = host.prefs.lock().unwrap();
            let mut s = lock();
            if action == "skipUpdate" {
                prefs.skipped = s
                    .offer
                    .as_ref()
                    .ok_or("Kein Update verfügbar.")?
                    .version()
                    .into();
                prefs.save()?;
            }
            s.check_id += 1;
            s.offer = None;
            s.update = Value::Null;
        }
        "dismissAlert" => lock().alert = Value::Null,
        _ => lock().edit(request)?,
    }
    Ok(())
}
