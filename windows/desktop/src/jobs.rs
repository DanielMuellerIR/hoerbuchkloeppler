use crate::{preview, session::*, Result};
use hbk_book::Book;
use hbk_platform::Destination;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tauri::WebviewWindow;

enum Imported {
    Project(Book, Vec<hbk_book::SourceIssue>, String),
    Files(Book, Value),
}

/// Die alte Sitzung bleibt bis zum Abschluss der gesamten Prüfung erhalten.
pub fn load(shared: Shared, window: WebviewWindow, paths: Vec<PathBuf>) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let project = paths.iter().any(|p| is_project(p));
    if project && paths.len() != 1 {
        return Err("Bitte ein Projekt oder mehrere Audiodateien öffnen.".into());
    }
    let mut s = shared.lock().unwrap();
    let cancel = s.begin(None)?;
    let settings = s.book.settings.clone();
    let artwork = s.book.cover.is_none() && !s.book.cover_suppressed;
    s.import = json!({"active":true,"completed":0,"total":0,"detail":"Quellen werden geprüft …"});
    drop(s);
    std::thread::spawn(move || {
        let result = (|| -> Result<Imported> {
            if project {
                let (mut book, revision) = Book::load_revision(&paths[0])?;
                hbk_import::prepare_project_cover(&mut book);
                let issues = book.issues(&cancel)?;
                return Ok(Imported::Project(book, issues, revision));
            }
            let tools = hbk_import::tools_dir()?;
            let start = Instant::now();
            let last = std::sync::Mutex::new(start);
            let progress = |done, total, name: &str| {
                let mut stamp = last.lock().unwrap();
                if stamp.elapsed() < Duration::from_millis(120) && done != total {
                    return;
                }
                *stamp = Instant::now();
                let mut s = shared.lock().unwrap();
                s.import = json!({"active":true,"completed":done,"total":total,"detail":name});
                s.emit(&window);
            };
            let (book, candidates) =
                hbk_import::import(&paths, &settings, &tools, &cancel, &progress, artwork)?;
            Ok(Imported::Files(book, candidates))
        })();
        let mut state = shared.lock().unwrap();
        state.finish();
        if !cancel.load(Ordering::Acquire) {
            if let Err(message) = result.and_then(|result| accept(&mut state, result, &paths)) {
                state.failure(message);
            }
        }
        state.emit(&window);
    });
    Ok(())
}

fn accept(s: &mut Session, result: Imported, paths: &[PathBuf]) -> Result<()> {
    match result {
        Imported::Project(book, issues, revision) => {
            let thumbnail = thumbnail(book.cover.as_deref())?;
            s.book = book;
            s.project = Some(paths[0].clone());
            s.project_revision = Some(revision);
            s.history = Default::default();
            s.issues = issues;
            s.candidates = Value::Null;
            s.thumbnail = thumbnail;
            s.cover_path = None;
            s.dirty = false;
            s.folder = None;
            s.original.clear();
        }
        Imported::Files(mut book, candidates) => {
            let first = s.book.chapters.is_empty();
            let previous: std::collections::HashSet<_> =
                s.book.chapters.iter().map(|c| &c.read_source).collect();
            book.chapters.retain(|c| !previous.contains(&c.read_source));
            if book.chapters.is_empty() {
                return Ok(());
            }
            if s.book.cover.is_none() && !s.book.cover_suppressed {
                s.thumbnail = thumbnail(book.cover.as_deref())?;
                s.book.cover = book.cover;
            }
            let mut select = false;
            let fields = &mut s.book.metadata;
            for (name, target, value) in [
                ("title", &mut fields.title, book.metadata.title),
                ("author", &mut fields.author, book.metadata.author),
            ] {
                if target.is_empty() {
                    if candidates[name].as_array().is_some_and(|v| v.len() == 1) {
                        *target = value;
                    } else if candidates[name].as_array().is_some_and(|v| !v.is_empty()) {
                        select = true;
                    }
                }
            }
            if select {
                s.candidates = candidates;
            }
            for (field, value) in [
                (&mut fields.series, book.metadata.series),
                (&mut fields.volume_number, book.metadata.volume_number),
                (&mut fields.language, book.metadata.language),
                (&mut fields.narrator, book.metadata.narrator),
            ] {
                if field.is_empty() {
                    *field = value;
                }
            }
            s.history.imported(&mut s.book, book.chapters);
            if first && paths.len() == 1 && paths[0].is_dir() {
                s.folder = Some(paths[0].clone());
                s.original = s
                    .book
                    .chapters
                    .iter()
                    .map(|c| (c.id.clone(), c.title.clone()))
                    .collect();
            }
            s.dirty = true;
        }
    }
    Ok(())
}

pub fn prepare(shared: Shared, window: WebviewWindow, base: PathBuf) -> Result<()> {
    let mut s = shared.lock().unwrap();
    if s.book.chapters.is_empty() {
        return Err("Keine Kapitel zum Exportieren.".into());
    }
    let paths = s.book.outputs(&base);
    // Die Identität muss schon beim Anzeigen der Vorschau gebunden sein.
    let targets = paths
        .iter()
        .map(|p| Destination::snapshot(p))
        .collect::<Result<Vec<_>>>()?;
    let flag = s.begin(Some("Quellen werden überprüft …"))?;
    let book = s.book.clone();
    drop(s);
    std::thread::spawn(move || {
        let result = book.issues(&flag);
        let mut s = shared.lock().unwrap();
        s.finish();
        if !flag.load(Ordering::Acquire) {
            match result {
                Ok(issues) => {
                    s.issues = issues;
                    if s.issues.is_empty() {
                        match preview::preview(&book, &paths) {
                            Ok(mut value) => {
                                value["replace"] = json!(targets
                                    .iter()
                                    .filter(|d| d.exists())
                                    .map(|d| d.path())
                                    .collect::<Vec<_>>());
                                s.preview = value;
                                s.targets = targets;
                            }
                            Err(e) => s.failure(e),
                        }
                    } else {
                        s.failure("Die markierten Quellen fehlen oder wurden geändert.");
                    }
                }
                Err(e) => s.failure(e),
            }
        }
        s.emit(&window);
    });
    Ok(())
}

pub fn export(shared: Shared, window: WebviewWindow) -> Result<()> {
    let mut s = shared.lock().unwrap();
    if s.preview.is_null() || s.targets.is_empty() {
        return Err("Bitte die Ausgabe erneut prüfen.".into());
    }
    let cancel = s.begin(None)?;
    let targets = std::mem::take(&mut s.targets);
    s.preview = Value::Null;
    let book = s.book.clone();
    s.conversion = json!({"active":true,"phase":"Vorbereitung","progress":0.0,"logs":[],"outputs":[],"succeeded":null,"segments":[]});
    drop(s);
    std::thread::spawn(move || {
        let mut published = Vec::new();
        let last = std::sync::Mutex::new(Instant::now());
        let progress = |phase: &str, fraction: f64, message: &str| {
            let mut s = shared.lock().unwrap();
            let label = match phase {
                "measuring_loudness" => "Lautheit messen",
                "decoding" => "Audio dekodieren",
                "encoding" => "Audio kodieren",
                "muxing" => "Hörbuch zusammensetzen",
                _ => "Vorbereitung",
            };
            s.conversion["phase"] = json!(label);
            s.conversion["progress"] = json!(fraction.clamp(0., 1.));
            if !message.is_empty() {
                log(&mut s, message, "info");
            }
            let mut last = last.lock().unwrap();
            if !message.is_empty() || last.elapsed() >= Duration::from_millis(150) {
                *last = Instant::now();
                s.tick(&window, "conversion");
            }
        };
        let result = hbk_import::tools_for(&["ffmpeg", "ffprobe"]).and_then(|tools| {
            hbk_media::encode(&book, &targets, &tools, &cancel, &progress, &mut published)
        });
        let mut s = shared.lock().unwrap();
        s.finish();
        let label = match &result {
            Ok(()) => "Hörbuch erzeugt",
            Err(_) if cancel.load(Ordering::Acquire) => "Abgebrochen",
            Err(_) => "Export fehlgeschlagen",
        };
        s.conversion["phase"] = json!(label);
        s.conversion["active"] = json!(false);
        s.conversion["outputs"] = json!(published);
        s.conversion["succeeded"] = json!(result.is_ok());
        if let Err(e) = result {
            log(&mut s, &e, "error");
        } else {
            log(&mut s, label, "success");
        }
        s.emit(&window);
    });
    Ok(())
}

fn log(s: &mut Session, message: &str, level: &str) {
    if let Some(log) = s.conversion["logs"].as_array_mut() {
        if log.len() >= 1000 {
            log.remove(0);
        }
        log.push(json!({"text":message,"level":level}));
    }
}

pub fn play(shared: Shared, window: WebviewWindow, id: String, seek: Option<f64>) -> Result<()> {
    let mut s = shared.lock().unwrap();
    let stop = seek.is_none() && s.playback.as_ref().is_some_and(|p| p.id == id);
    s.stop();
    if stop {
        return Ok(());
    }
    let chapter = s
        .book
        .chapters
        .iter()
        .find(|c| c.id == id)
        .ok_or("Kein Kapitel ausgewählt.")?;
    let offset = seek.unwrap_or(0.).clamp(0., chapter.duration);
    if offset >= chapter.duration {
        return Ok(());
    }
    let player = hbk_playback::Player::start(
        &hbk_import::tools_for(&["ffmpeg"])?,
        &chapter.read_source,
        chapter.start + offset,
        chapter.duration - offset,
    )?;
    let token = s.revision + 1;
    s.play_state = json!({"id":id,"position":offset,"playing":true});
    s.playback = Some(Playback {
        id,
        offset,
        player,
        token,
    });
    drop(s);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(200));
        let mut s = shared.lock().unwrap();
        let Some(p) = s.playback.as_ref().filter(|p| p.token == token) else {
            break;
        };
        match p.player.position() {
            Ok(Some(position)) => s.play_state["position"] = json!(offset + position),
            result => {
                s.stop();
                if let Err(e) = result {
                    s.failure(e);
                }
                s.emit(&window);
                break;
            }
        }
        s.tick(&window, "playback");
    });
    Ok(())
}
