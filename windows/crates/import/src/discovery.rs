use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::check;

#[derive(Clone, Debug)]
pub(crate) struct Input {
    pub source: PathBuf,
    pub read: PathBuf,
}
#[derive(Default)]
pub(crate) struct Discovery {
    pub audio: Vec<Input>,
    pub images: Vec<PathBuf>,
    seen: HashMap<PathBuf, usize>,
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

fn natural(left: &str, right: &str) -> Ordering {
    let (a, b) = (left.to_lowercase(), right.to_lowercase());
    let (mut x, mut y) = (a.as_str(), b.as_str());
    while !x.is_empty() && !y.is_empty() {
        let c = x.chars().next().unwrap();
        let d = y.chars().next().unwrap();
        if c.is_ascii_digit() && d.is_ascii_digit() {
            let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
            let (m, n) = (digits(x), digits(y));
            // Auch mehrstellige Nummern jenseits der Integergrenze sind sortierbar.
            let (p, q) = (
                x[..m].trim_start_matches('0'),
                y[..n].trim_start_matches('0'),
            );
            let order = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
            if order != Ordering::Equal {
                return order;
            }
            x = &x[m..];
            y = &y[n..];
        } else {
            if c != d {
                return c.cmp(&d);
            }
            x = &x[c.len_utf8()..];
            y = &y[d.len_utf8()..];
        }
    }
    x.len().cmp(&y.len()).then_with(|| left.cmp(right))
}

fn scan(folder: &Path, cancel: &AtomicBool, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))? {
        check(cancel)?;
        entries.push(entry.map_err(|e| e.to_string())?.path());
    }
    entries.sort_by(|x, y| {
        natural(
            &x.file_name().unwrap().to_string_lossy(),
            &y.file_name().unwrap().to_string_lossy(),
        )
    });
    for path in entries {
        check(cancel)?;
        let info = path
            .symlink_metadata()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            // Junctions und Platzhalter dürfen keine weiteren Verzeichnisbäume einbeziehen.
            if info.is_dir() && info.file_attributes() & 0x400 != 0 {
                continue;
            }
        }
        if info.is_dir() {
            scan(&path, cancel, files)?;
        } else if info.is_file() || (info.is_symlink() && path.is_file()) {
            files.push(path);
        }
    }
    Ok(())
}

pub(crate) fn discover(paths: &[PathBuf], cancel: &AtomicBool) -> Result<Discovery, String> {
    let mut result = Discovery::default();
    for path in paths {
        check(cancel)?;
        let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
        let mut files = vec![];
        let folder = absolute.is_dir();
        if folder {
            scan(&absolute, cancel, &mut files)?;
        } else {
            files.push(absolute);
        }
        for source in files {
            check(cancel)?;
            if !source.is_file() {
                return Err(format!("Keine reguläre Datei: {}", source.display()));
            }
            let read =
                dunce::canonicalize(&source).map_err(|e| format!("{}: {e}", source.display()))?;
            let exts = [extension(&source), extension(&read)];
            if exts
                .iter()
                .any(|x| matches!(x.as_str(), "mp3" | "m4a" | "m4b" | "mp4" | "wav" | "flac"))
            {
                if let Some(&i) = result.seen.get(&read) {
                    if result.audio[i].source == read && source.is_symlink() {
                        result.audio[i].source = source;
                    }
                } else {
                    result.seen.insert(read.clone(), result.audio.len());
                    result.audio.push(Input { source, read });
                }
            } else if exts
                .iter()
                .any(|x| matches!(x.as_str(), "jpg" | "jpeg" | "png"))
            {
                result.images.push(read);
            } else if !folder {
                return Err(format!("Nicht unterstützte Datei: {}", source.display()));
            }
        }
    }
    if result.audio.is_empty() {
        return Err("Keine Audiodateien gefunden.".into());
    }
    Ok(result)
}

#[test]
fn discs_and_explicit_order() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = ["CD10/1.mp3", "CD2/10.wav", "CD2/2.flac"].map(|v| tmp.path().join(v));
    for path in &paths {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, []).unwrap();
    }
    let flag = AtomicBool::new(false);
    let list = discover(&[tmp.path().to_owned()], &flag).unwrap();
    assert_eq!(list.audio[0].source, paths[2]);
    assert_eq!(list.audio[2].source, paths[0]);
    let list = discover(
        &[paths[1].clone(), paths[0].clone(), paths[1].clone()],
        &flag,
    )
    .unwrap();
    assert_eq!(list.audio.len(), 2);
    assert_eq!(list.audio[0].source, paths[1]);
}

pub(crate) fn compare(a: &Path, b: &Path) -> Ordering {
    for (x, y) in a.components().zip(b.components()) {
        let result = natural(
            &x.as_os_str().to_string_lossy(),
            &y.as_os_str().to_string_lossy(),
        );
        if result != Ordering::Equal {
            return result;
        }
    }
    a.components().count().cmp(&b.components().count())
}
