use crate::{edit, Result};
use base64::Engine;
use hbk_book::{Book, Settings, SourceIssue};
use hbk_platform::Destination;
use hbk_playback::Player;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tauri::{Emitter, WebviewWindow};

pub type Shared = Arc<Mutex<Session>>;

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    pub audio: Settings,
    pub automatic_updates: bool,
    pub skipped: String,
    pub last_check: u64,
    #[serde(skip)]
    pub path: PathBuf,
}
impl Preferences {
    pub fn load(path: PathBuf) -> Self {
        let mut prefs: Self = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        prefs.path = path;
        prefs.audio.use_parallel_encoding = true;
        prefs
    }
    pub fn save(&self) -> Result<()> {
        let parent = self.path.parent().ok_or("Fehlender Einstellungsordner")?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(tmp.as_file(), self).map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(&self.path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub struct Playback {
    pub id: String,
    pub offset: f64,
    pub player: Player,
    pub token: u64,
}

#[derive(Default)]
pub struct Session {
    pub revision: u64,
    pub book: Book,
    pub history: edit::History,
    pub project: Option<PathBuf>,
    pub project_revision: Option<String>,
    pub folder: Option<PathBuf>,
    pub original: Vec<(String, String)>,
    pub cover_path: Option<PathBuf>,
    pub thumbnail: Option<String>,
    pub dirty: bool,
    pub automatic: bool,
    pub operation: Option<Arc<AtomicBool>>,
    pub busy: Option<String>,
    pub import: Value,
    pub issues: Vec<SourceIssue>,
    pub candidates: Value,
    pub conversion: Value,
    pub targets: Vec<Destination>,
    pub preview: Value,
    pub playback: Option<Playback>,
    pub play_state: Value,
    pub file_info: Value,
    pub update: Value,
    pub offer: Option<hbk_update::Offer>,
    pub alert: Value,
    pub tools: Value,
    pub initial: Vec<PathBuf>,
    pub loaded: bool,
    pub check_id: u64,
}

impl Session {
    pub fn new(prefs: &Preferences, tools: &Value, initial: Vec<PathBuf>) -> Shared {
        Arc::new(Mutex::new(Self {
            book: Book {
                settings: prefs.audio.clone(),
                ..Book::default()
            },
            automatic: prefs.automatic_updates,
            tools: tools.clone(),
            initial,
            ..Self::default()
        }))
    }
    pub fn stop(&mut self) {
        self.playback = None;
        self.play_state = Value::Null;
    }
    pub fn begin(&mut self, message: Option<&str>) -> Result<Arc<AtomicBool>> {
        if self.operation.is_some() {
            return Err("Es läuft bereits ein Vorgang.".into());
        }
        self.stop();
        let flag = Arc::new(AtomicBool::new(false));
        self.operation = Some(flag.clone());
        self.busy = message.map(str::to_string);
        Ok(flag)
    }
    pub fn finish(&mut self) {
        self.operation = None;
        self.busy = None;
        self.import = Value::Null;
    }
    pub fn cancel(&self) {
        if let Some(flag) = &self.operation {
            flag.store(true, Ordering::Release);
        }
    }
    pub fn failure(&mut self, message: impl ToString) {
        self.alert = json!({"title":"Vorgang fehlgeschlagen","message":message.to_string()});
    }
    pub fn can_handoff(&self) -> bool {
        self.folder.is_some()
            && !self.book.chapters.is_empty()
            && self.original.len() == self.book.chapters.len()
            && self
                .original
                .iter()
                .zip(&self.book.chapters)
                .all(|((id, title), c)| *id == c.id && *title == c.title)
    }
    pub fn edit(&mut self, mut req: Value) -> Result<()> {
        if req["action"] == "splitChapter" {
            let playback = self
                .playback
                .as_ref()
                .filter(|p| p.id == req["id"])
                .ok_or("Keine Wiedergabe für dieses Kapitel.")?;
            let elapsed = playback
                .player
                .position()?
                .ok_or("Die Wiedergabe ist beendet.")?;
            req["position"] = json!(playback.offset + elapsed);
        }
        let was_empty = self.book.chapters.is_empty();
        self.stop();
        self.history.apply(&mut self.book, &req)?;
        self.issues
            .retain(|issue| self.book.chapters.iter().any(|c| c.source_id == issue.id));
        self.dirty = true;
        if self.book.chapters.is_empty() || was_empty {
            self.thumbnail = thumbnail(self.book.cover.as_deref())?;
            self.candidates = Value::Null;
            self.cover_path = None;
            self.folder = None;
        }
        Ok(())
    }
    pub fn state(&mut self) -> Value {
        self.revision += 1;
        let chapters:Vec<_>=self.book.chapters.iter().enumerate().map(|(i,c)|json!({
            "id":c.id,"title":c.title,"name":c.source.file_name().unwrap_or_default().to_string_lossy(),
            "duration":c.duration,"canMergeNext":edit::can_merge(&self.book.chapters,i)
        })).collect();
        let mut settings = json!(self.book.settings);
        settings["automaticUpdates"] = json!(self.automatic);
        let mut import = self.import.clone();
        import["issues"] = json!(self.issues);
        json!({
            "updatesSupported":self.tools["updatesSupported"],"sampleRateOptions":hbk_book::AAC_RATES,"revision":self.revision,"chapters":chapters,"metadata":self.book.metadata,
            "settings":settings,"dirty":self.dirty,"projectPath":self.project,
            "canUndo":self.history.can_undo(),"canRedo":self.history.can_redo(),
            "canOpenCLI":self.can_handoff(),"canExport":self.issues.is_empty() && !self.book.chapters.is_empty(),
            "cliHelp":if self.can_handoff(){"Befehl kopieren und Terminal öffnen"}else{"Für einen unveränderten Ordnerimport verfügbar"},
            "busy":self.busy,"import":import,"cover":self.thumbnail,"tools":self.tools,"candidates":self.candidates,
            "playback":self.play_state,"fileInfo":self.file_info,"conversion":self.conversion,
            "outputPreview":self.preview,"update":self.update,"alert":self.alert
        })
    }
    pub fn emit(&mut self, window: &WebviewWindow) {
        let _ = window.emit_to(window.label(), "state", self.state());
    }

    pub fn tick(&mut self, window: &WebviewWindow, key: &str) {
        self.revision += 1;
        let data = match key {
            "playback" => &self.play_state,
            "conversion" => &self.conversion,
            _ => return,
        };
        let _ = window.emit_to(
            window.label(),
            "state",
            json!({"revision":self.revision,"partial":true,(key):data}),
        );
    }
}

pub fn thumbnail(bytes: Option<&[u8]>) -> Result<Option<String>> {
    let Some(bytes) = bytes else { return Ok(None) };
    let image = hbk_import::decode_cover(bytes)?.thumbnail(420, 420);
    let mut buffer = Cursor::new(Vec::new());
    image
        .write_to(&mut buffer, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(buffer.into_inner())
    )))
}

pub fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("hkproject"))
}
