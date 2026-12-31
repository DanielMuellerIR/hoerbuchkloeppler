//! Gemeinsamer Import für Desktop und CLI. Nur vollständige Stapel werden übernommen.
mod discovery;
mod probe;
use discovery::{discover, Input};
use hbk_book::{Book, Settings};
use image::ImageReader;
use serde_json::{json, Value};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Mutex,
};
use std::time::Duration;

const MAX_COVER: usize = 32 * 1024 * 1024;
type Progress<'a> = &'a (dyn Fn(usize, usize, &str) + Sync);

fn adjacent_tools_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("Kein Programmordner")?.join("tools");
    #[cfg(target_os = "macos")]
    let dir = if !dir.is_dir() {
        PathBuf::from("/opt/homebrew/bin")
    } else {
        dir
    };
    Ok(dir)
}

fn require_program(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let path = program(dir, name);
    if !path.is_file() {
        return Err(format!("Werkzeug {name} fehlt in {}", dir.display()));
    }
    Ok(path)
}

pub fn locate_tool(name: &str) -> Result<PathBuf, String> {
    require_program(&adjacent_tools_dir()?, name)
}

const IMPORT_TOOLS: &[&str] = &["ffmpeg", "ffprobe", "mediainfo"];

pub fn tools_dir() -> Result<PathBuf, String> {
    tools_for(IMPORT_TOOLS)
}

pub fn tools_for(names: &[&str]) -> Result<PathBuf, String> {
    let dir = adjacent_tools_dir()?;
    for name in names {
        require_program(&dir, name)?;
    }
    Ok(dir)
}

pub fn program(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

fn version_matches(name: &str, detail: &str) -> bool {
    match name {
        "ffmpeg" | "ffprobe" => detail
            .trim_start()
            .strip_prefix(name)
            .and_then(|s| s.strip_prefix(" version "))
            .is_some_and(|s| !s.trim().is_empty()),
        "mediainfo" => detail
            .lines()
            .any(|line| line.trim_start().starts_with("MediaInfoLib - v")),
        _ => false,
    }
}

fn probe_version(
    dir: &Path,
    name: &str,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String, String> {
    check(cancel)?;
    let flag = if name == "mediainfo" {
        "--Version"
    } else {
        "-version"
    };
    let out = hbk_platform::run(
        Command::new(require_program(dir, name)?).arg(flag),
        cancel,
        timeout,
        256 * 1024,
    )
    .map_err(|error| format!("{name}: {error}"))?;
    let detail = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || detail.trim().is_empty() {
        return Err(format!("{name} konnte nicht starten."));
    }
    if !version_matches(name, &detail) {
        return Err(format!("Unerwartete Versionsausgabe von {name}."));
    }
    Ok(detail.into_owned())
}

pub fn tool_version(name: &str) -> Result<String, String> {
    probe_version(
        &adjacent_tools_dir()?,
        name,
        Duration::from_secs(5),
        &AtomicBool::new(false),
    )
}

/// Projektdateien benötigen keine Importanalyse. Die Versionsausgabe
/// unterscheidet FFprobe auch von einem versehentlich umbenannten FFmpeg.
pub fn export_tools(cancel: &AtomicBool) -> Result<PathBuf, String> {
    let dir = adjacent_tools_dir()?;
    for name in ["ffmpeg", "ffprobe"] {
        probe_version(&dir, name, Duration::from_secs(8), cancel)?;
    }
    Ok(dir)
}

pub fn health() -> Result<(), String> {
    let dir = adjacent_tools_dir()?;
    for name in IMPORT_TOOLS {
        probe_version(&dir, name, Duration::from_secs(8), &AtomicBool::new(false))?;
    }
    Ok(())
}

pub fn safe_name(title: &str) -> String {
    let mut name = String::new();
    for c in title
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .chars()
    {
        let next = if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
            '-'
        } else {
            c
        };
        if name.len() + next.len_utf8() > 231 {
            break;
        }
        name.push(next);
    }
    let name = name.trim_end_matches([' ', '.']);
    if name.is_empty() {
        return "Hoerbuch".into();
    }
    let base = name
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (base.starts_with("COM") || base.starts_with("LPT"))
        && matches!(
            base.get(3..),
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
    {
        format!("_{name}")
    } else {
        name.to_string()
    }
}

pub fn decode_cover(data: &[u8]) -> Result<image::DynamicImage, String> {
    if data.is_empty() || data.len() > MAX_COVER {
        return Err("Cover ist leer oder größer als 32 MiB.".into());
    }
    let mut decoder = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 * 1024 * 1024);
    decoder.limits(limits);
    decoder
        .decode()
        .map_err(|e| format!("Ungültiges Cover: {e}"))
}

/// Entspricht der Projektübernahme auf dem Mac: Das Projekt bleibt bei
/// unlesbarem Cover verwendbar und ein bewusst unterdrücktes Bild bleibt aus.
pub fn prepare_project_cover(book: &mut Book) {
    if book.cover_suppressed
        || book
            .cover
            .as_deref()
            .is_some_and(|bytes| decode_cover(bytes).is_err())
    {
        book.cover = None;
    }
}

pub fn cover(path: &Path) -> Result<Vec<u8>, String> {
    if !path.is_file() {
        return Err("Cover ist keine reguläre Datei.".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    file.take(MAX_COVER as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    decode_cover(&data)?;
    Ok(data)
}

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Import abgebrochen.".into())
    } else {
        Ok(())
    }
}

pub fn load(
    paths: &[PathBuf],
    settings: &Settings,
    tools: &Path,
    cancel: &AtomicBool,
    progress: Progress,
) -> Result<Book, String> {
    load_with_artwork(paths, settings, tools, cancel, progress, true)
}
pub fn load_with_artwork(
    paths: &[PathBuf],
    settings: &Settings,
    tools: &Path,
    cancel: &AtomicBool,
    progress: Progress,
    analyze_artwork: bool,
) -> Result<Book, String> {
    import(paths, settings, tools, cancel, progress, analyze_artwork).map(|(book, _)| book)
}

pub fn import(
    paths: &[PathBuf],
    settings: &Settings,
    tools: &Path,
    cancel: &AtomicBool,
    progress: Progress,
    analyze_artwork: bool,
) -> Result<(Book, Value), String> {
    let files = discover(paths, cancel)?;
    let total = files.audio.len();
    let next = AtomicUsize::new(0);
    // Jeder Index gehört genau einem Worker. Erst nach Abschluss in Eingangsfolge lesen.
    let results = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..settings.import_worker_limit.clamp(1, 8).min(total) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if cancel.load(Ordering::Acquire) || i >= total {
                    break;
                }
                let input = &files.audio[i];
                let result = probe::analyze(input, tools, cancel)
                    .map_err(|e| format!("{}: {e}", input.source.display()));
                let mut completed = results.lock().unwrap();
                completed.push((i, result));
                progress(
                    completed.len(),
                    total,
                    &input
                        .source
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy(),
                );
            });
        }
    });
    check(cancel)?;
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(i, _)| *i);
    let errors = results
        .iter()
        .filter_map(|(_, r)| r.as_ref().err())
        .cloned()
        .collect::<Vec<_>>();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let mut parts = results
        .into_iter()
        .map(|(_, r)| r)
        .collect::<Result<Vec<_>, _>>()?;
    let first = files
        .audio
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| discovery::compare(&a.source, &b.source))
        .unwrap()
        .0;
    let (metadata, candidates) =
        probe::metadata(&files.audio[first], &parts[first], tools, cancel)?;
    let mut book = Book {
        settings: settings.clone(),
        metadata,
        ..Book::default()
    };
    for (source, part) in files.audio.iter().zip(&mut parts) {
        book.chapters.append(&mut part.chapters);
        if analyze_artwork && book.cover.is_none() {
            if let Some(stream) = part.artwork {
                book.cover = probe::extract(source, tools, cancel, stream);
            }
        }
    }
    if analyze_artwork && book.cover.is_none() {
        if let Some(path) = files
            .images
            .iter()
            .max_by_key(|p| p.metadata().map(|m| m.len()).unwrap_or(0))
        {
            book.cover = cover(path).ok();
        }
    }
    check(cancel)?;
    Ok((book, candidates))
}

#[test]
fn unsafe_names() {
    assert_eq!(safe_name("..NUL.txt"), "_NUL.txt");
    assert_eq!(safe_name("Hör/buch:*?"), "Hör-buch---");
    assert_eq!(safe_name(" . "), "Hoerbuch");
    assert!(safe_name(&"🎧".repeat(90)).len() <= 231);
}

#[test]
fn project_drops_unreadable_artwork_and_keeps_suppression() {
    let mut book = Book {
        cover: Some(b"kein Bild".to_vec()),
        ..Book::default()
    };
    prepare_project_cover(&mut book);
    assert!(book.cover.is_none());
    assert!(!book.cover_suppressed);

    let mut valid = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(1, 1)
        .write_to(&mut valid, image::ImageFormat::Png)
        .unwrap();
    book.cover = Some(valid.into_inner());
    prepare_project_cover(&mut book);
    assert!(book.cover.is_some());
    book.cover_suppressed = true;
    prepare_project_cover(&mut book);
    assert!(book.cover.is_none());
    assert!(book.cover_suppressed);
}

#[cfg(test)]
mod tool_tests {
    use super::*;

    #[test]
    fn version_output_identifies_the_tool() {
        assert!(version_matches("ffprobe", "ffprobe version 9.1"));
        assert!(!version_matches("ffprobe", "ffmpeg version 9.1"));
        assert!(!version_matches("ffmpeg", "unbekannt"));
        assert!(version_matches(
            "mediainfo",
            "MediaInfo Command line,\r\nMediaInfoLib - v26.10"
        ));
        assert!(!version_matches("mediainfo", "ffprobe version 9.1"));
    }

    #[test]
    fn cancelled_probe_stops_before_tool_lookup() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(true);
        assert_eq!(
            probe_version(dir.path(), "ffprobe", Duration::from_secs(1), &cancel).unwrap_err(),
            check(&cancel).unwrap_err()
        );
    }

    #[test]
    fn ffprobe_must_really_start() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(program(dir.path(), "ffprobe"), b"invalid").unwrap();
        assert!(require_program(dir.path(), "ffprobe").is_ok());
        let error = probe_version(
            dir.path(),
            "ffprobe",
            Duration::from_secs(1),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(error.contains("ffprobe"));
    }
}
