use hbk_book::Book;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;
const AAC_FRAME_SAMPLES: u64 = 1024;
const BLOCK_SAMPLES: u64 = 256 * AAC_FRAME_SAMPLES;
const BLOCK_CONTEXT_SAMPLES: u64 = 6 * AAC_FRAME_SAMPLES;

pub fn preview(book: &Book, targets: &[PathBuf]) -> Result<Value, String> {
    let groups = book.groups();
    if groups.is_empty() || groups.len() != targets.len() {
        return Err("Die Ausgabevorschau benötigt zu jeder Kapitelgruppe eine Zieldatei.".into());
    }
    if targets.iter().any(|target| target.file_name().is_none()) {
        return Err("Mindestens einem Ausgabeziel fehlt der Dateiname.".into());
    }
    let duration = book
        .chapters
        .iter()
        .map(|chapter| chapter.duration)
        .sum::<f64>();
    if !duration.is_finite() || book.chapters.iter().any(|chapter| chapter.duration <= 0.0) {
        return Err("Ungültige Kapiteldauer für die Ausgabevorschau.".into());
    }

    let settings = book.settings.normalized();
    let rate = f64::from(settings.sample_rate);
    let pcm_stride = if settings.is_mono { 2_u64 } else { 4 };
    let bitrate = f64::from(settings.bits_per_second().unwrap_or(48_000));
    let cover_bytes = book
        .cover
        .as_ref()
        .filter(|_| !book.cover_suppressed)
        .map_or(0, |cover| cover.len() as u64);
    let mut wav_bytes = 0_u64;
    let mut parallel_peak = 0;
    let mut target_bytes = 0_u64;
    let mut chapter_text_peak = 0;
    let workers = settings.effective_worker_limit() as u64;

    // Die Direktkodierung prüft per ffprobe, ob alle Abschnitte die Quelle
    // vollständig abdecken. Die Vorschau plant den Platz für den regulären
    // Export, weil sich die Quelldauer aus dem Projekt allein nicht ableiten lässt.
    for group in groups {
        let chapters = &book.chapters[group];
        let mut group_samples = 0_u64;
        let mut chapter_text = 0_u64;
        for chapter in chapters {
            let samples = bytes(chapter.duration * rate);
            group_samples = group_samples.saturating_add(samples);
            wav_bytes = wav_bytes
                .saturating_add(samples.saturating_mul(pcm_stride))
                .saturating_add(4 * KIB);
            chapter_text = chapter_text.saturating_add(
                (chapter.title.len() as u64)
                    .saturating_mul(2)
                    .saturating_add(128),
            );
        }
        chapter_text_peak = chapter_text_peak.max(chapter_text);

        let packets = group_samples.div_ceil(AAC_FRAME_SAMPLES).saturating_add(2);
        // FFmpeg kodiert auf die Zielbitrate. Kurze Abschnitte und Container
        // brauchen Spielraum für AAC-Vorlauf, Paket- und Kapiteltabellen.
        let aac = bytes(packets as f64 * AAC_FRAME_SAMPLES as f64 / rate * bitrate / 8.0 * 1.25);
        target_bytes = target_bytes
            .saturating_add(aac)
            .saturating_add(cover_bytes)
            .saturating_add(packets.saturating_mul(16))
            .saturating_add(chapter_text)
            .saturating_add(MIB);

        if settings.use_parallel_encoding {
            // Über alle Gruppen bleiben die geschnittenen WAVs liegen. Jeweils
            // eine Gruppe hält zusätzlich PCM, angehängtes ADTS und pro
            // aktivem Worker eine PCM-Datei mit Überlappung.
            let blocks = group_samples.div_ceil(BLOCK_SAMPLES).min(workers);
            let block_bytes = group_samples
                .min(BLOCK_SAMPLES + BLOCK_CONTEXT_SAMPLES)
                .saturating_mul(pcm_stride)
                .saturating_add(4 * KIB);
            let extra = group_samples
                .saturating_mul(pcm_stride)
                .saturating_add(aac)
                .saturating_add(packets.saturating_mul(7))
                .saturating_add(blocks.saturating_mul(block_bytes));
            parallel_peak = parallel_peak.max(extra);
        }
    }

    let temp_bytes = wav_bytes
        .saturating_add(parallel_peak)
        .saturating_add(cover_bytes)
        .saturating_add(chapter_text_peak)
        // Die Lautheitsmessung verwendet die WAVs über eine weitere Concat-Liste.
        .saturating_add((book.chapters.len() as u64).saturating_mul(80))
        .saturating_add(MIB);

    let temp = storage(&std::env::temp_dir());
    let mut destinations = targets
        .iter()
        .filter_map(|path| path.parent())
        .map(|parent| {
            storage(if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            })
        });
    let target = destinations.next().and_then(|first| {
        let mut first = first?;
        for next in destinations {
            let next = next?;
            if first.same_volume(&next) != Some(true) {
                return None;
            }
            first.available = first
                .available
                .zip(next.available)
                .map(|(left, right)| left.min(right));
        }
        Some(first)
    });
    let shares_volume = temp
        .as_ref()
        .zip(target.as_ref())
        .and_then(|(temp, target)| temp.same_volume(target));

    Ok(json!({
        "chapterCount": book.chapters.len(),
        "duration": duration,
        "outputPaths": targets.iter().map(|path| path.to_string_lossy()).collect::<Vec<_>>(),
        "tempBytes": temp_bytes,
        "targetBytes": target_bytes,
        "tempVolume": temp.as_ref().and_then(|volume| volume.label.as_deref()),
        "targetVolume": target.as_ref().and_then(|volume| volume.label.as_deref()),
        "availableTempBytes": temp.as_ref().and_then(|volume| volume.available),
        "availableTargetBytes": target.as_ref().and_then(|volume| volume.available),
        "sharesVolume": shares_volume,
    }))
}

fn bytes(value: f64) -> u64 {
    value.ceil() as u64
}

struct Storage {
    label: Option<String>,
    identity: Option<String>,
    available: Option<u64>,
}

impl Storage {
    fn same_volume(&self, other: &Self) -> Option<bool> {
        self.identity
            .as_ref()
            .zip(other.identity.as_ref())
            .map(|(first, second)| first.eq_ignore_ascii_case(second))
    }
}

#[cfg(target_os = "linux")]
fn storage(path: &Path) -> Option<Storage> {
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let device = path.metadata().ok()?.dev();
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::uninit();
    // statvfs initialisiert die Struktur nur bei Erfolg.
    let stats = unsafe {
        if libc::statvfs(name.as_ptr(), info.as_mut_ptr()) != 0 {
            return None;
        }
        info.assume_init()
    };
    Some(Storage {
        label: Some(path.display().to_string()),
        identity: Some(device.to_string()),
        available: stats.f_bavail.checked_mul(stats.f_frsize),
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
fn storage(_: &Path) -> Option<Storage> {
    None
}

#[cfg(windows)]
fn storage(path: &Path) -> Option<Storage> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    };

    let path = path.canonicalize().ok()?;
    let input: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0;
    let mut root = vec![0_u16; 32_768];
    let mut volume = [0_u16; 128];
    // Die Pfade sind NUL-terminiert und die Ausgabepuffer vollständig
    // initialisiert. Der freie Platz berücksichtigt das Kontingent des Benutzers.
    let available =
        (unsafe { GetDiskFreeSpaceExW(input.as_ptr(), &mut available, null_mut(), null_mut()) }
            != 0)
            .then_some(available);
    let found_root =
        unsafe { GetVolumePathNameW(input.as_ptr(), root.as_mut_ptr(), root.len() as u32) } != 0;
    let found_guid = found_root
        && unsafe {
            GetVolumeNameForVolumeMountPointW(
                root.as_ptr(),
                volume.as_mut_ptr(),
                volume.len() as u32,
            )
        } != 0;

    fn utf16(buffer: &[u16]) -> String {
        let length = buffer
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..length])
    }
    let label = found_root.then(|| {
        let root = utf16(&root);
        if let Some(unc) = root.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else {
            root.strip_prefix(r"\\?\").unwrap_or(&root).to_owned()
        }
    });
    // Dieselbe lokale Partition kann mehrere Laufwerksbuchstaben oder
    // Einhängepunkte haben. Netzwerkfreigaben liefern keine Volume-GUID.
    let identity = if found_guid {
        Some(utf16(&volume))
    } else {
        label.clone()
    };
    Some(Storage {
        label,
        identity,
        available,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbk_book::Chapter;

    #[test]
    fn estimates_all_wavs_and_adds_scratch_for_only_one_parallel_group() {
        let mut book = Book {
            chapters: [3_600.0, 3_600.0]
                .into_iter()
                .map(|duration| Chapter {
                    duration,
                    ..Chapter::default()
                })
                .collect(),
            cover: Some(vec![0_u8; 5000]),
            ..Book::default()
        };
        book.settings.max_duration_hours = Some(1);
        book.settings.use_parallel_encoding = false;
        let targets = ["Test-01.m4b", "Test-02.m4b"].map(PathBuf::from);
        let standard = preview(&book, &targets).unwrap();
        let wav = 7_200 * 32_000 * 2;
        assert!(standard["tempBytes"].as_u64().unwrap() >= wav);
        assert_eq!(standard["duration"], 7_200.0);
        assert_eq!(standard["outputPaths"], json!(targets));
        book.settings.use_parallel_encoding = true;
        let parallel = preview(&book, &targets).unwrap();
        let extra =
            parallel["tempBytes"].as_u64().unwrap() - standard["tempBytes"].as_u64().unwrap();
        assert!(extra > wav / 2 && extra < wav);
        assert_eq!(standard["targetBytes"], parallel["targetBytes"]);

        book.cover_suppressed = true;
        let without_cover = preview(&book, &targets).unwrap();
        assert_eq!(
            parallel["tempBytes"].as_u64().unwrap() - without_cover["tempBytes"].as_u64().unwrap(),
            5000
        );
        assert_eq!(
            parallel["targetBytes"].as_u64().unwrap()
                - without_cover["targetBytes"].as_u64().unwrap(),
            10_000
        );
    }

    #[test]
    fn requires_a_filename_for_every_group() {
        let book = Book {
            chapters: vec![Chapter {
                duration: 1.0,
                ..Chapter::default()
            }],
            ..Book::default()
        };
        assert!(preview(&book, &[]).is_err());
        assert!(preview(&book, &[PathBuf::new()]).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn temp_reports_volume_and_free_bytes_on_windows() {
        let temp = storage(&std::env::temp_dir()).unwrap();
        assert!(temp.label.is_some());
        assert!(temp.available.is_some());
        assert_eq!(temp.same_volume(&temp), Some(true));
    }
}
