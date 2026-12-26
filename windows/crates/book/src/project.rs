use crate::{Book, Chapter, Metadata, Settings, SourceIssue};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata as FileMetadata, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::NamedTempFile;
use uuid::Uuid;

mod save_lock;

const PROJECT_LIMIT: usize = 48 * 1024 * 1024;
const COVER_LIMIT: usize = 32 * 1024 * 1024;
const TIME_LIMIT: f64 = i64::MAX as f64;
const INVALID_TIMES: &str = "Kapitelzeiten oder Gesamtdauer des Projekts sind ungültig.";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Project {
    #[serde(default = "format_v1")]
    format_version: u32,
    sources: Vec<Source>,
    sections: Vec<Section>,
    #[serde(default, deserialize_with = "default_if_null")]
    metadata: Metadata,
    #[serde(default, deserialize_with = "default_if_null")]
    settings: Settings,
    #[serde(skip_serializing_if = "Option::is_none")]
    cover_data: Option<String>,
    #[serde(default, deserialize_with = "default_if_null")]
    cover_suppressed: bool,
}

fn format_v1() -> u32 {
    1
}

pub(crate) fn default_if_null<'de, D: serde::Deserializer<'de>, T: Deserialize<'de> + Default>(
    decoder: D,
) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(decoder)?.unwrap_or_default())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    id: Uuid,
    location: Location,
    read_location: Location,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Section {
    id: Uuid,
    #[serde(rename = "sourceID")]
    source_id: Uuid,
    start: f64,
    duration: f64,
    title: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    path: String,
    is_relative: bool,
}

fn valid_relative(path: &str) -> bool {
    !path.starts_with('/')
        && path
            .split('/')
            .any(|segment| !segment.is_empty() && segment != ".")
        && path.split('/').all(|segment| {
            segment.is_empty()
                || segment == "."
                || (!segment.ends_with(['.', ' ']) && !segment.contains(['\\', ':', '\0']))
        })
}

#[cfg(windows)]
fn valid_windows_components(path: &str) -> bool {
    !path.contains(['?', '*', '<', '>', '|', '"'])
        && path.split('/').all(|segment| {
            let name = segment.split('.').next().unwrap_or_default().trim_end();
            let name = name.to_ascii_uppercase();
            !matches!(
                name.as_str(),
                "CON" | "CONIN$" | "CONOUT$" | "PRN" | "AUX" | "NUL"
            ) && !["COM", "LPT"].iter().any(|prefix| {
                matches!(
                    name.strip_prefix(*prefix),
                    Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
                )
            })
        })
}

fn windows_drive_path(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'/', ..] if drive.is_ascii_alphabetic())
}

fn valid_absolute(path: &str) -> bool {
    if path.contains('\0') || !path.starts_with('/') {
        return false;
    }
    if let Some(network) = path.strip_prefix("//") {
        return network.contains('/')
            && valid_relative(network)
            && !network.contains(['?', '*', '<', '>', '|', '"']);
    }
    if let Some(drive) = path
        .strip_prefix('/')
        .filter(|path| windows_drive_path(path))
    {
        return valid_relative(&drive[3..]) && !drive.contains(['?', '*', '<', '>', '|', '"']);
    }
    // Ein POSIX-Pfad ist auf Windows ein fremder Pfad ohne Laufwerk.
    true
}

// Auf APFS sind kanonisch gleiche Schreibweisen austauschbar, auf NTFS
// nicht. Bei fehlendem Original nur NFC/NFD desselben relativen Namens
// probieren. Vor dem Export gilt weiterhin die vollständige SHA-256-Prüfung.
#[cfg(windows)]
fn relative_source(parent: &Path, relative: &str) -> PathBuf {
    use windows_sys::Win32::Globalization::{NormalizationC, NormalizationD, NormalizeString};
    let exact = parent.join(relative);
    if relative.is_ascii() || !matches!(exact.try_exists(), Ok(false)) {
        return exact;
    }
    let mut resolved = parent.to_owned();
    for component in relative.split('/').filter(|c| !c.is_empty() && *c != ".") {
        let path = resolved.join(component);
        if component.is_ascii() || !matches!(path.try_exists(), Ok(false)) {
            resolved = path;
            continue;
        }
        let wide: Vec<_> = component.encode_utf16().collect();
        if wide.len() > 1024 {
            return exact;
        }
        let mut found = None;
        for form in [NormalizationC, NormalizationD] {
            let mut out = [0u16; 256];
            // Eingabe und Ausgabe besitzen die jeweils angegebenen UTF-16-Längen.
            let count = unsafe {
                NormalizeString(
                    form,
                    wide.as_ptr(),
                    wide.len() as i32,
                    out.as_mut_ptr(),
                    out.len() as i32,
                )
            };
            if count <= 0 {
                continue;
            }
            if let Ok(name) = String::from_utf16(&out[..count as usize]) {
                let candidate = resolved.join(name);
                if matches!(candidate.try_exists(), Ok(true)) && found.as_ref() != Some(&candidate)
                {
                    if found.is_some() {
                        return exact;
                    }
                    found = Some(candidate);
                }
            }
        }
        let Some(actual) = found else {
            return exact;
        };
        resolved = actual;
    }
    resolved
}

impl Location {
    fn resolve(&self, parent: &Path) -> Result<PathBuf, String> {
        if self.is_relative && valid_relative(&self.path) {
            #[cfg(windows)]
            if !valid_windows_components(&self.path) {
                return Err(format!(
                    "Quellpfad enthält einen unter Windows unzulässigen Namen: {}",
                    self.path
                ));
            }
            #[cfg(windows)]
            return Ok(relative_source(parent, &self.path));
            #[cfg(not(windows))]
            return Ok(parent.join(&self.path));
        }
        if !self.is_relative && valid_absolute(&self.path) {
            #[cfg(windows)]
            if let Some(drive) = self
                .path
                .strip_prefix('/')
                .filter(|path| windows_drive_path(path))
            {
                if !valid_windows_components(&drive[3..]) {
                    return Err(format!(
                        "Quellpfad enthält einen unter Windows unzulässigen Namen: {}",
                        self.path
                    ));
                }
                return Ok(PathBuf::from(drive));
            }
            #[cfg(windows)]
            if self.path.starts_with("//") && !valid_windows_components(&self.path) {
                return Err(format!(
                    "Quellpfad enthält einen unter Windows unzulässigen Namen: {}",
                    self.path
                ));
            }
            return Ok(PathBuf::from(&self.path));
        }
        Err(format!("Ungültiger Quellpfad im Projekt: {}", self.path))
    }

    fn from_path(path: &Path, parent: &Path) -> Result<Self, String> {
        let absolute = absolute_path(path)?;
        if let Ok(relative) = absolute.strip_prefix(parent) {
            let path = slash_path(relative)?;
            if valid_relative(&path) {
                return Ok(Self {
                    path,
                    is_relative: true,
                });
            }
        }
        let mut path = slash_path(&absolute)?;
        #[cfg(windows)]
        {
            // Der Mac-Leser erwartet '/'. Die zusätzliche Wurzel vor einem
            // Windows-Laufwerk hält diese Einträge in v1 eindeutig absolut.
            if let Some(tail) = path.strip_prefix("//?/UNC/") {
                path = format!("//{tail}");
            } else if let Some(tail) = path
                .strip_prefix("//?/")
                .filter(|tail| windows_drive_path(tail))
            {
                path = format!("/{tail}");
            } else if windows_drive_path(&path) {
                path.insert(0, '/');
            }
        }
        #[cfg(not(windows))]
        let _ = &mut path;

        if !valid_absolute(&path) {
            return Err(format!("Ungültiger absoluter Quellpfad: {path}"));
        }
        Ok(Self {
            path,
            is_relative: false,
        })
    }
}

fn slash_path(path: &Path) -> Result<String, String> {
    let path = path
        .to_str()
        .ok_or_else(|| format!("Pfad enthält ungültiges Unicode: {}", path.display()))?;
    #[cfg(windows)]
    return Ok(path.replace('\\', "/"));
    #[cfg(not(windows))]
    Ok(path.to_owned())
}

fn absolute_path(path: &Path) -> Result<PathBuf, String> {
    #[cfg(windows)]
    if path.has_root() && !path.is_absolute() {
        // Beim erneuten Speichern einen fremden POSIX-Pfad bewahren.
        return Ok(path.to_owned());
    }
    if path.as_os_str().is_empty() {
        return Err("Leerer Dateipfad.".into());
    }
    let path = std::path::absolute(path).map_err(|error| error.to_string())?;
    // Rein lexikalisch normalisieren. Die sichtbare Verknüpfung eines
    // Projekts kann auch dann gespeichert werden, wenn ihr Ziel fehlt.
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                result.pop();
            }
            Component::CurDir => {}
            _ => result.push(component),
        }
    }
    #[cfg(unix)]
    if path.as_os_str().as_encoded_bytes().starts_with(b"//") {
        return Ok(PathBuf::from(format!("/{}", result.display())));
    }
    Ok(result)
}

fn parent(path: &Path) -> Result<PathBuf, String> {
    absolute_path(path)?
        .parent()
        .filter(|_| path.file_name().is_some())
        .map(Path::to_owned)
        .ok_or_else(|| "Projektpfad hat keinen Dateinamen.".into())
}

fn require_native(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    let foreign = !path.is_absolute()
        && (path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_))));
    #[cfg(not(windows))]
    let foreign = path.to_str().is_some_and(|path| {
        path.starts_with("//") || path.strip_prefix('/').is_some_and(windows_drive_path)
    });
    if foreign {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Pfad stammt von einer anderen Plattform.",
        ));
    }
    Ok(())
}

fn open_regular(path: &Path) -> std::io::Result<(File, FileMetadata)> {
    require_native(path)?;
    if !fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Keine reguläre Datei.",
        ));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Auch ein nach der Typprüfung eingeschobenes FIFO darf nicht blockieren.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let snapshot = file.metadata()?;
    if !snapshot.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Keine reguläre Datei.",
        ));
    }
    Ok((file, snapshot))
}

fn same_snapshot(first: &FileMetadata, second: &FileMetadata) -> bool {
    if first.len() != second.len() || first.modified().ok() != second.modified().ok() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        first.dev() == second.dev()
            && first.ino() == second.ino()
            && first.ctime() == second.ctime()
            && first.ctime_nsec() == second.ctime_nsec()
    }
    #[cfg(not(unix))]
    {
        first.created().ok() == second.created().ok()
    }
}

#[cfg(windows)]
fn windows_file_id(file: &File) -> std::io::Result<(u32, u32, u32)> {
    use std::{mem::MaybeUninit, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::GetFileInformationByHandle;

    let mut information = MaybeUninit::uninit();
    // Der File-Handle bleibt gültig. Windows initialisiert die Struktur nur
    // bei Erfolg, deshalb wird sie erst nach der Rückgabeprüfung gelesen.
    let result =
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), information.as_mut_ptr()) };
    if result == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let information = unsafe { information.assume_init() };
    Ok((
        information.dwVolumeSerialNumber,
        information.nFileIndexHigh,
        information.nFileIndexLow,
    ))
}

fn cancellation(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Abgebrochen".into());
    }
    Ok(())
}

pub fn fingerprint(path: &Path, cancel: &AtomicBool) -> Result<String, String> {
    cancellation(cancel)?;
    let unreadable = |error| {
        format!(
            "Quelle fehlt oder ist nicht lesbar: {} ({error})",
            path.display()
        )
    };
    let (mut file, original) = open_regular(path).map_err(unreadable)?;
    #[cfg(windows)]
    let file_id = windows_file_id(&file).map_err(unreadable)?;
    let mut sha = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut left = original.len();
    let changed = || {
        format!(
            "Quelle wurde während der Prüfung verändert: {}",
            path.display()
        )
    };
    while left > 0 {
        cancellation(cancel)?;
        let size = left.min(buffer.len() as u64) as usize;
        let count = file.read(&mut buffer[..size]).map_err(unreadable)?;
        if count == 0 {
            return Err(changed());
        }
        sha.update(&buffer[..count]);
        left -= count as u64;
    }
    let (current_file, current) = open_regular(path).map_err(unreadable)?;
    if !same_snapshot(&original, &file.metadata().map_err(unreadable)?)
        || !same_snapshot(&original, &current)
    {
        return Err(changed());
    }
    #[cfg(windows)]
    if windows_file_id(&current_file).map_err(unreadable)? != file_id {
        return Err(changed());
    }
    #[cfg(not(windows))]
    drop(current_file);
    cancellation(cancel)?;
    Ok(format!("{:x}", sha.finalize()))
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl Book {
    pub fn load(path: &Path) -> Result<Self, String> {
        Self::load_revision(path).map(|(book, _)| book)
    }

    /// Die Bindung gilt für genau die Bytes, aus denen das Buch entstand.
    pub fn load_revision(path: &Path) -> Result<(Self, String), String> {
        let parent = parent(path)?;
        let (file, snapshot) = open_regular(path)
            .map_err(|error| format!("Projektdatei kann nicht gelesen werden: {error}"))?;
        if snapshot.len() > PROJECT_LIMIT as u64 {
            return Err("Projektdatei überschreitet 48 MiB.".into());
        }
        let mut bytes = Vec::new();
        (&file)
            .take(PROJECT_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > PROJECT_LIMIT {
            return Err("Projektdatei überschreitet 48 MiB.".into());
        }
        if bytes.len() as u64 != snapshot.len()
            || !same_snapshot(
                &snapshot,
                &file.metadata().map_err(|error| error.to_string())?,
            )
        {
            return Err("Projektdatei wurde beim Lesen verändert.".into());
        }

        #[derive(Deserialize)]
        struct VersionProbe {
            #[serde(rename = "formatVersion", default = "v1")]
            version: serde_json::Value,
        }
        fn v1() -> serde_json::Value {
            serde_json::Value::from(1)
        }
        let probe: VersionProbe = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Ungültige Projektdatei: {error}"))?;
        match probe.version.as_u64() {
            Some(1) => {}
            Some(version) => {
                return Err(format!("Projektversion {version} wird nicht unterstützt."))
            }
            None => {
                return Err(
                    "Projektversion ist keine Zahl; die Datei stammt aus einem anderen Format."
                        .into(),
                )
            }
        }
        // Fehlendes Versionsfeld war in älteren v1-Dateien zulässig.
        let project: Project = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Ungültige Projektdatei: {error}"))?;
        let mut sources = HashMap::new();
        for source in project.sources {
            let location = source.location.resolve(&parent)?;
            let read_location = source.read_location.resolve(&parent)?;
            if !valid_hash(&source.sha256)
                || sources
                    .insert(
                        source.id,
                        (location, read_location, source.sha256.to_ascii_lowercase()),
                    )
                    .is_some()
            {
                return Err("Ungültige Quellen im Projekt.".into());
            }
        }
        let mut section_ids = HashSet::new();
        let mut chapters = Vec::with_capacity(project.sections.len());
        for section in project.sections {
            let (source, read_source, sha256) = sources
                .get(&section.source_id)
                .ok_or("Abschnitt verweist auf eine unbekannte Quelle.")?;
            if !section_ids.insert(section.id) {
                return Err("Doppelte Abschnitts-ID im Projekt.".into());
            }
            chapters.push(Chapter {
                id: section.id.hyphenated().to_string(),
                source_id: section.source_id.hyphenated().to_string(),
                source: source.clone(),
                read_source: read_source.clone(),
                start: section.start,
                duration: section.duration,
                title: section.title,
                sha256: sha256.clone(),
            });
        }
        let cover = project
            .cover_data
            .map(|encoded| {
                if encoded.len() > COVER_LIMIT.div_ceil(3) * 4 {
                    return Err("Cover überschreitet 32 MiB.".to_string());
                }
                STANDARD
                    .decode(encoded)
                    .map_err(|_| "Ungültige Base64-Coverdaten.".into())
            })
            .transpose()?;
        let result = Self {
            chapters,
            metadata: project.metadata,
            settings: project.settings,
            cover,
            cover_suppressed: project.cover_suppressed,
        };
        result.validate()?;
        Ok((result, format!("{:x}", Sha256::digest(&bytes))))
    }

    fn validate(&self) -> Result<(), String> {
        if self
            .cover
            .as_ref()
            .is_some_and(|cover| cover.len() > COVER_LIMIT)
        {
            return Err("Cover überschreitet 32 MiB.".into());
        }
        let mut total = 0.0;
        for chapter in &self.chapters {
            total += chapter.duration;
            if !chapter.start.is_finite()
                || chapter.start < 0.0
                || chapter.duration <= 0.0
                || !((chapter.start + chapter.duration) * 600.0 < TIME_LIMIT
                    && total * 1_000.0 < TIME_LIMIT)
            {
                return Err(INVALID_TIMES.into());
            }
        }
        for group in self.groups() {
            let mut duration = 0.0;
            let mut end = 0.0;
            for chapter in &self.chapters[group] {
                duration += chapter.duration;
                let next_end = (duration * 1_000.0).trunc();
                if next_end <= end {
                    return Err(INVALID_TIMES.into());
                }
                end = next_end;
            }
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let revision = Self::revision(path)?;
        self.save_revision(path, revision.as_deref()).map(|_| ())
    }

    pub fn revision(path: &Path) -> Result<Option<String>, String> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Ok(m) if m.is_file() && m.len() <= PROJECT_LIMIT as u64 => {
                fingerprint(path, &AtomicBool::new(false)).map(Some)
            }
            _ => Err("Projektziel ist keine reguläre Projektdatei bis 48 MiB.".into()),
        }
    }

    pub fn save_revision(&self, path: &Path, expected: Option<&str>) -> Result<String, String> {
        self.validate()?;
        let parent = parent(path)?;
        require_native(path).map_err(|error| error.to_string())?;
        let destination = parent.join(
            path.file_name()
                .ok_or("Projektpfad hat keinen Dateinamen.")?,
        );
        let canonical_destination = destination.canonicalize().ok();
        let mut sources = Vec::new();
        let mut sections = Vec::new();
        let mut bindings = HashMap::new();
        let mut section_ids = HashSet::new();
        for chapter in &self.chapters {
            let id = Uuid::parse_str(&chapter.id).map_err(|_| "Ungültige Abschnitts-ID.")?;
            let source_id =
                Uuid::parse_str(&chapter.source_id).map_err(|_| "Ungültige Quell-ID.")?;
            if !section_ids.insert(id) || !valid_hash(&chapter.sha256) {
                return Err(
                    "Ungültige oder doppelte Abschnitts-ID oder ungültiger SHA-256-Wert.".into(),
                );
            }
            let binding = (&chapter.source, &chapter.read_source, &chapter.sha256);
            if let Some(previous) = bindings.insert(source_id, binding) {
                if previous != binding {
                    return Err("Kapitel derselben Quelle haben widersprüchliche Bindungen.".into());
                }
            } else {
                for input in [&chapter.source, &chapter.read_source] {
                    if require_native(input).is_ok()
                        && (absolute_path(input)? == destination
                            || canonical_destination.as_ref().is_some_and(|existing| {
                                input
                                    .canonicalize()
                                    .as_ref()
                                    .is_ok_and(|input| input == existing)
                            }))
                    {
                        return Err("Projektdatei würde eine Audioquelle ersetzen.".into());
                    }
                }
                sources.push(Source {
                    id: source_id,
                    location: Location::from_path(&chapter.source, &parent)?,
                    read_location: Location::from_path(&chapter.read_source, &parent)?,
                    sha256: chapter.sha256.to_ascii_lowercase(),
                });
            }
            sections.push(Section {
                id,
                source_id,
                start: chapter.start,
                duration: chapter.duration,
                title: chapter.title.clone(),
            });
        }
        let project = Project {
            format_version: 1,
            sources,
            sections,
            metadata: self.metadata.clone(),
            settings: self.settings.normalized(),
            cover_data: self.cover.as_ref().map(|cover| STANDARD.encode(cover)),
            cover_suppressed: self.cover_suppressed,
        };
        let mut staged = NamedTempFile::new_in(&parent).map_err(|error| error.to_string())?;
        {
            let mut writer = BufWriter::new(staged.as_file_mut());
            serde_json::to_writer_pretty(&mut writer, &project)
                .map_err(|error| error.to_string())?;
            writer.flush().map_err(|error| error.to_string())?;
        }
        if staged
            .as_file()
            .metadata()
            .map_err(|error| error.to_string())?
            .len()
            > PROJECT_LIMIT as u64
        {
            return Err("Projektdatei überschreitet 48 MiB.".into());
        }
        staged
            .as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        let hash = fingerprint(staged.path(), &AtomicBool::new(false))?;
        // Die Sperre gilt über die Revisionsprüfung und die atomare Übernahme.
        let _guard = save_lock::acquire(&parent)
            .map_err(|error| format!("Projektordner konnte nicht gesperrt werden: {error}"))?;
        if Self::revision(&destination)?.as_deref() != expected {
            return Err("Das Projekt wurde seit dem Öffnen geändert. Bitte unter einem anderen Namen speichern.".into());
        }
        let stored = if expected.is_some() {
            staged.persist(destination)
        } else {
            staged.persist_noclobber(destination)
        };
        stored.map_err(|error| {
            format!(
                "Projektdatei konnte nicht gespeichert werden: {}",
                error.error
            )
        })?;
        Ok(hash)
    }

    pub fn issues(&self, cancel: &AtomicBool) -> Result<Vec<SourceIssue>, String> {
        let mut seen = HashMap::new();
        let mut hashes = HashMap::new();
        let mut reported = HashSet::new();
        let mut issues = Vec::new();
        for chapter in &self.chapters {
            cancellation(cancel)?;
            let binding = (&chapter.source, &chapter.read_source, &chapter.sha256);
            let reason = if let Some(previous) = seen.insert(&chapter.source_id, binding) {
                if previous == binding {
                    continue;
                }
                "Kapitel derselben Quelle haben widersprüchliche Bindungen"
            } else {
                let read = require_native(&chapter.read_source)
                    .and_then(|()| chapter.read_source.canonicalize());
                let visible =
                    require_native(&chapter.source).and_then(|()| chapter.source.canonicalize());
                match (visible, read) {
                    (Ok(visible), Ok(read)) if visible == read => {
                        let hash = hashes
                            .entry(read.clone())
                            .or_insert_with(|| fingerprint(&read, cancel));
                        cancellation(cancel)?;
                        match hash {
                            Ok(value) if value.eq_ignore_ascii_case(&chapter.sha256) => continue,
                            Ok(_) => "Quelle wurde verändert",
                            Err(error) if error.starts_with("Quelle wurde während") => {
                                "Quelle wurde verändert"
                            }
                            Err(_) => "Quelle fehlt oder ist nicht lesbar",
                        }
                    }
                    (Ok(_), Ok(_)) => "Verknüpfung wurde verändert",
                    _ => "Quelle fehlt oder ist nicht lesbar",
                }
            };
            if reported.insert(&chapter.source_id) {
                issues.push(SourceIssue {
                    id: chapter.source_id.clone(),
                    path: chapter.source.to_string_lossy().into(),
                    reason: reason.into(),
                });
            }
        }
        cancellation(cancel)?;
        Ok(issues)
    }

    pub fn groups(&self) -> Vec<Range<usize>> {
        let mut groups = Vec::new();
        let mut start = 0;
        let mut duration = 0.0;
        let limit = self
            .settings
            .max_duration_hours
            .filter(|hours| (1..=i64::MAX as u64).contains(hours))
            .map(|hours| hours as f64 * 3_600.0);
        for (index, chapter) in self.chapters.iter().enumerate() {
            if index > start && limit.is_some_and(|limit| duration + chapter.duration > limit) {
                groups.push(start..index);
                start = index;
                duration = 0.0;
            }
            duration += chapter.duration;
        }
        if start < self.chapters.len() {
            groups.push(start..self.chapters.len());
        }
        groups
    }

    pub fn outputs(&self, base: &Path) -> Vec<PathBuf> {
        let count = self.groups().len();
        if count == 1 {
            return vec![base.into()];
        }
        (1..=count)
            .map(|index| {
                let mut name = base.file_stem().unwrap_or_default().to_owned();
                name.push(format!("-{index:02}"));
                if let Some(extension) = base.extension() {
                    name.push(".");
                    name.push(extension);
                }
                base.with_file_name(name)
            })
            .collect()
    }

    pub fn inspect(&self, outputs: &[PathBuf], issues: &[SourceIssue]) -> serde_json::Value {
        let chapters: Vec<_> = self
            .chapters
            .iter()
            .map(|chapter| {
                serde_json::json!({
                    "source": chapter.source.to_string_lossy(),
                    "readSource": chapter.read_source.to_string_lossy(),
                    "start": chapter.start,
                    "duration": chapter.duration,
                    "title": chapter.title,
                })
            })
            .collect();
        let outputs: Vec<_> = outputs
            .iter()
            .map(|output| output.to_string_lossy())
            .collect();
        serde_json::json!({
            "schemaVersion": 1,
            "metadata": self.metadata,
            "settings": self.settings.normalized(),
            "duration": self.chapters.iter().map(|chapter| chapter.duration).sum::<f64>(),
            "chapters": chapters,
            "sourceIssues": issues,
            "outputs": outputs,
            "hasCover": !self.cover_suppressed && self.cover.as_ref().is_some_and(|cover| !cover.is_empty()),
        })
    }
}

pub fn output_language(value: &str) -> Result<String, String> {
    let lowercase = value.trim().to_lowercase();
    let code = lowercase
        .split(['-', '_'])
        .find(|part| !part.is_empty())
        .unwrap_or_default();
    if code.is_empty() {
        return Ok(String::new());
    }
    // ISO-Alias-Tabelle aus Foundation/ICU, analog zum Export der Mac-App.
    if let Some(mapped) = include_str!("language_codes.txt").lines().find_map(|line| {
        let (key, mapped) = line.split_once(' ')?;
        (key == code).then_some(mapped)
    }) {
        return Ok(mapped.into());
    }
    if code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return Ok(code.into());
    }
    Err("Sprache als dreistelligen ISO-639-2-Code angeben, z. B. deu oder eng.".into())
}

#[cfg(all(test, windows))]
#[test]
fn relative_unicode_prefers_exact_spelling() {
    let root = tempfile::tempdir().unwrap();
    let composed = root.path().join("Ö.wav");
    let decomposed = root.path().join("O\u{308}.wav");
    std::fs::write(&composed, b"original").unwrap();
    assert_eq!(relative_source(root.path(), "O\u{308}.wav"), composed);
    std::fs::write(&decomposed, b"zweite Datei").unwrap();
    assert_eq!(relative_source(root.path(), "O\u{308}.wav"), decomposed);
    assert_eq!(relative_source(root.path(), "Ö.wav"), composed);
}
