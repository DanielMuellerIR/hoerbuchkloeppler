use hbk_book::{fingerprint, output_language, Book, Chapter, Settings};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use tempfile::tempdir;
use uuid::Uuid;

const SOURCE_ID: &str = "1792DE1E-4488-43AA-B6FE-D0CC2201EE0C";
const SECTION_ID: &str = "33570B4B-34EC-44FA-8CFE-55C3DB727876";
const ORIGINAL_HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn document(path: &str, relative: bool) -> Value {
    json!({
        "sources": [{
            "id": SOURCE_ID,
            "location": {"path": path, "isRelative": relative},
            "readLocation": {"path": path, "isRelative": relative},
            "sha256": ORIGINAL_HASH,
        }],
        "sections": [{
            "id": SECTION_ID, "sourceID": SOURCE_ID,
            "start": 2.5, "duration": 3.2, "title": "Grüße 🎧",
        }],
        "metadata": {"title": "", "author": null, "genre": null, "volumeNumber": "2"},
        "settings": {"bitrate": "32000", "sampleRate": [], "workerLimit": 3}
    })
}

fn write(path: &Path, document: &Value) {
    fs::write(path, serde_json::to_vec_pretty(document).unwrap()).unwrap();
}

#[test]
fn relative_project_survives_move_and_checks_the_whole_source() {
    let dir = tempdir().unwrap();
    let folder = dir.path().join("Buch");
    let audio_dir = folder.join("Ton");
    fs::create_dir_all(&audio_dir).unwrap();
    let audio = audio_dir.join("O’Brian 🎙.m4b");
    fs::write(&audio, b"abc").unwrap();

    let original = folder.join("Mac.hkproject");
    write(&original, &document("Ton/O’Brian 🎙.m4b", true));
    let cancel = AtomicBool::new(false);
    let mut book = Book::load(&original).unwrap();
    assert_eq!(book.chapters[0].source_id, SOURCE_ID.to_lowercase());
    assert_eq!(book.chapters[0].source, audio);
    assert_eq!(book.metadata.genre, "Hörbuch");
    assert_eq!(book.metadata.volume_number, "2");
    assert_eq!(book.settings.sample_rate, 32_000);
    assert_eq!(book.settings.bits_per_second(), Some(32_000));
    assert_eq!(book.settings.worker_limit, Some(3));
    assert!(book.issues(&cancel).unwrap().is_empty());

    book.chapters[0].title = "Überarbeitet".into();
    let saved = folder.join("Windows.hkproject");
    book.save(&saved).unwrap();
    let file: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(file["formatVersion"], 1);
    assert_eq!(
        file["sources"][0]["location"],
        json!({
            "path": "Ton/O’Brian 🎙.m4b", "isRelative": true
        })
    );
    assert_eq!(file["sections"][0]["sourceID"], SOURCE_ID.to_lowercase());
    let moved = dir.path().join("Unterwegs");
    fs::rename(&folder, &moved).unwrap();
    let updated = Book::load(&moved.join("Windows.hkproject")).unwrap();
    assert_eq!(updated.chapters[0].title, "Überarbeitet");
    assert_eq!(updated.chapters[0].start, 2.5);
    assert!(updated.issues(&cancel).unwrap().is_empty());

    let moved_audio = moved.join("Ton/O’Brian 🎙.m4b");
    fs::write(&moved_audio, b"abd").unwrap();
    assert_eq!(
        updated.issues(&cancel).unwrap()[0].reason,
        "Quelle wurde verändert"
    );
    fs::remove_file(moved_audio).unwrap();
    let missing = Book::load(&moved.join("Windows.hkproject")).unwrap();
    assert_eq!(
        missing.issues(&cancel).unwrap()[0].reason,
        "Quelle fehlt oder ist nicht lesbar"
    );

    let restored = moved.join("Fehlend.hkproject");
    missing.save(&restored).unwrap();
    assert_eq!(
        Book::load(&restored).unwrap().chapters[0].sha256,
        ORIGINAL_HASH
    );
}

#[test]
fn rejects_future_versions_dangling_sections_and_escaping_paths() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("Test.hkproject");
    write(&path, &json!({"formatVersion": 8, "placeholder": []}));
    assert!(Book::load(&path).unwrap_err().contains("Projektversion 8"));
    write(&path, &json!({"formatVersion": null}));
    assert!(Book::load(&path).unwrap_err().contains("Projektversion"));
    for malicious in [
        "../datei",
        "dir/../datei",
        "dir/.. /datei",
        "dir\\..\\datei",
        "/datei",
        "C:/datei",
        "C:datei",
        "//NAS/Freigabe/datei",
        "dir/quelle:stream",
    ] {
        write(&path, &document(malicious, true));
        assert!(Book::load(&path).is_err(), "{malicious}");
    }
    let mut invalid = document("Ton.m4b", true);
    invalid["sections"][0]["sourceID"] = json!(Uuid::new_v4());
    write(&path, &invalid);
    assert!(Book::load(&path).unwrap_err().contains("unbekannte Quelle"));
}

#[test]
fn counts_only_valid_millisecond_intervals_and_splits_at_chapter_boundaries() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("Test.hkproject");
    let mut document = document("Ton.m4b", true);
    document["sections"][0]["duration"] = json!(0.0009);
    write(&path, &document);
    assert!(Book::load(&path).unwrap_err().contains("Kapitelzeiten"));

    let mut book = Book::default();
    assert!(book.groups().is_empty());
    assert!(book.outputs(Path::new("Buch.m4b")).is_empty());
    book.settings.max_duration_hours = Some(1);
    book.chapters = [1_000.0, 2_600.0, 4_000.0, 0.1]
        .into_iter()
        .map(|duration| Chapter {
            duration,
            ..Chapter::default()
        })
        .collect();
    assert_eq!(book.groups(), vec![0..2, 2..3, 3..4]);
    let outputs = book.outputs(Path::new("Bücher/Buch.mp4.m4b"));
    assert_eq!(outputs[0], Path::new("Bücher/Buch.mp4-01.m4b"));
    assert_eq!(outputs[2], Path::new("Bücher/Buch.mp4-03.m4b"));
    let inspect = book.inspect(&outputs, &[]);
    assert_eq!(inspect["schemaVersion"], 1);
    assert_eq!(inspect["duration"], 7_600.1);
    assert!(inspect["chapters"][0].get("sha256").is_none());
    assert_eq!(inspect["settings"]["maxDurationHours"], 1);
    assert_eq!(inspect["sourceIssues"], json!([]));
}

#[test]
fn handles_foreign_absolute_paths_without_resolving_against_the_current_directory() {
    let dir = tempdir().unwrap();
    let project = dir.path().join("Test.hkproject");
    let saved = dir.path().join("Neu.hkproject");
    #[cfg(windows)]
    let foreign = "/Users/Person/a.m4b";
    #[cfg(not(windows))]
    let foreign = "/C:/Users/Person/a.m4b";
    write(&project, &document(foreign, false));
    let book = Book::load(&project).unwrap();
    assert_eq!(book.issues(&AtomicBool::new(false)).unwrap().len(), 1);
    book.save(&saved).unwrap();
    let stored: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(stored["sources"][0]["location"]["path"], foreign);
    assert_eq!(stored["sources"][0]["location"]["isRelative"], false);
}

#[test]
fn validates_before_replacing_a_previous_project_or_its_sources() {
    let dir = tempdir().unwrap();
    let audio = dir.path().join("Ton.m4b");
    let project = dir.path().join("Test.hkproject");
    fs::write(&audio, b"abc").unwrap();
    write(&project, &document("Ton.m4b", true));
    let mut book = Book::load(&project).unwrap();
    assert!(book.save(&audio).unwrap_err().contains("Audioquelle"));
    assert_eq!(fs::read(audio).unwrap(), b"abc");
    let original = fs::read(&project).unwrap();
    book.chapters[0].duration = f64::NAN;
    assert!(book.save(&project).is_err());
    assert_eq!(fs::read(&project).unwrap(), original);
    book.chapters[0].duration = 3.2;
    book.cover = Some(vec![0; 32 * 1024 * 1024 + 1]);
    assert!(book.save(&project).unwrap_err().contains("32 MiB"));
    assert_eq!(fs::read(&project).unwrap(), original);
}

#[test]
fn normalizes_audio_fields_and_language_independently() {
    let settings: Settings = serde_json::from_value(json!({
        "isMono": false, "bitrate": "±8k", "sampleRate": 96000,
        "maxDurationHours": 9223372036854775807_u64, "workerLimit": 300,
        "importWorkerLimit": 8, "isVerbose": "ja", "normalizeLoudness": true,
    }))
    .unwrap();
    assert!(!settings.is_mono);
    assert_eq!(settings.bitrate, "48k");
    assert_eq!(settings.sample_rate, 32_000);
    assert_eq!(settings.worker_limit, None);
    assert_eq!(settings.max_duration_hours, Some(i64::MAX as u64));
    assert_eq!(settings.import_worker_limit, 8);
    assert!(!settings.is_verbose);
    assert!(settings.normalize_loudness);
    assert_eq!(output_language(" DE-de ").unwrap(), "deu");
    assert_eq!(output_language("fr").unwrap(), "fra");
    assert_eq!(output_language("xyz").unwrap(), "xyz");
    assert!(output_language("german").is_err());
}

#[test]
fn fingerprints_bytes_and_honors_cancellation() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("Ton.m4b");
    fs::write(&source, b"abc").unwrap();
    assert_eq!(
        fingerprint(&source, &AtomicBool::new(false)).unwrap(),
        ORIGINAL_HASH
    );
    assert!(fingerprint(&source, &AtomicBool::new(true)).is_err());
    assert!(fingerprint(dir.path(), &AtomicBool::new(false)).is_err());
}

#[test]
fn second_window_cannot_overwrite_saved_revision() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("Projekt.hkproject");
    fs::write(
        &path,
        serde_json::to_vec(&document("Quelle.wav", true)).unwrap(),
    )
    .unwrap();
    let (mut book, original) = Book::load_revision(&path).unwrap();
    book.metadata.title = "Erstes Fenster".to_string();
    let current = book.save_revision(&path, Some(&original)).unwrap();
    assert_eq!(Book::revision(&path).unwrap(), Some(current));
    book.metadata.title = "Zweites Fenster".to_string();
    assert!(book.save_revision(&path, Some(&original)).is_err());
    assert_eq!(Book::load(&path).unwrap().metadata.title, "Erstes Fenster");
}
