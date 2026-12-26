use hbk_book::{fingerprint, Book, Chapter, Metadata, Settings};
use hbk_platform::Destination;
use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;

const RATE: u32 = 32_000;

#[test]
#[ignore = "Benötigt FFmpeg und ffprobe im Ordner HBK_MEDIA_TEST_TOOLS."]
fn echte_m4b_aus_geschnittenen_quellen() {
    let dir = tempfile::tempdir().unwrap();
    let tools = std::env::var_os("HBK_MEDIA_TEST_TOOLS").expect("Medienwerkzeuge");
    let tools = Path::new(&tools);
    let cancel = AtomicBool::new(false);
    let mut chapters = Vec::new();
    for (index, frequency) in [440, 660, 880].into_iter().enumerate() {
        let path = dir.path().join(format!("{index} – 🎧's.wav"));
        write_wave(&path, frequency, if index == 1 { 78 } else { 4 });
        chapters.push(Chapter {
            id: format!("Kapitel {index}"),
            source_id: format!("Quelle {index}"),
            source: path.clone(),
            read_source: path.clone(),
            start: 0.1,
            duration: [3.607, 77.719, 3.833][index],
            title: match index {
                0 => r"Teil # = ; \".to_owned(),
                1 => "🛠".repeat(150),
                _ => r"Teil # = ; \\".to_owned(),
            },
            sha256: fingerprint(&path, &cancel).unwrap(),
        });
    }
    let cover = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 8, 215, 99, 248, 207, 192, 0, 0,
        3, 1, 1, 0, 24, 221, 141, 176, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let mut book = Book {
        chapters,
        metadata: Metadata {
            title: "Märchen # = ;".into(),
            author: "Prüfautor".into(),
            ..Default::default()
        },
        settings: Settings {
            normalize_loudness: true,
            ..Default::default()
        },
        cover: Some(cover.to_vec()),
        cover_suppressed: false,
    };

    for parallel in [false, true] {
        book.settings.use_parallel_encoding = parallel;
        let output = dir.path().join(if parallel {
            "parallel.m4b"
        } else {
            "standard.m4b"
        });
        let destination = Destination::snapshot(&output).unwrap();
        let mut published = Vec::new();
        hbk_media::encode(
            &book,
            &[destination],
            tools,
            &cancel,
            &|_, _, _| {},
            &mut published,
        )
        .unwrap();
        assert_eq!(published, [output.clone()]);
        let probe = if cfg!(windows) {
            "ffprobe.exe"
        } else {
            "ffprobe"
        };
        let inspected = Command::new(tools.join(probe))
            .args([
                "-v",
                "error",
                "-show_format",
                "-show_chapters",
                "-of",
                "json",
            ])
            .arg(&output)
            .output()
            .unwrap();
        assert!(inspected.status.success());
        let inspected: Value = serde_json::from_slice(&inspected.stdout).unwrap();
        assert_eq!(inspected["format"]["tags"]["title"], "Märchen # = ;");
        assert_eq!(inspected["format"]["tags"]["artist"], "Prüfautor");
        let starts: Vec<_> = inspected["chapters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|chapter| chapter["start_time"].as_str().unwrap())
            .collect();
        assert_eq!(starts, ["0.000000", "3.607000", "81.326000"]);
        let reported = inspected["chapters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|chapter| chapter["tags"]["title"].as_str().unwrap());
        assert!(reported.eq(book.chapters.iter().map(|chapter| chapter.title.as_str())));
        let container = std::fs::read(&output).unwrap();
        assert!(!container.windows(4).any(|bytes| bytes == b"chpl"));
    }
}

#[test]
#[ignore = "Benötigt FFmpeg und ffprobe im Ordner HBK_MEDIA_TEST_TOOLS."]
fn direktlauf_und_abbruch_bewahren_bestehendes_ziel() {
    let dir = tempfile::tempdir().unwrap();
    let tools = std::env::var_os("HBK_MEDIA_TEST_TOOLS").expect("Medienwerkzeuge");
    let tools = Path::new(&tools);
    let cancel = AtomicBool::new(false);
    let path = dir.path().join("Quelle.wav");
    write_wave(&path, 440, 4);
    let book = Book {
        chapters: vec![Chapter {
            id: "Kapitel 1".into(),
            source_id: "Quelle 1".into(),
            source: path.clone(),
            read_source: path.clone(),
            start: 0.0,
            duration: 4.0,
            title: "Kapitel 1".into(),
            sha256: fingerprint(&path, &cancel).unwrap(),
        }],
        ..Default::default()
    };
    let original_source = std::fs::read(&path).unwrap();
    let mut conflicting = Vec::new();
    let error = hbk_media::encode(
        &book,
        &[Destination::snapshot(&path).unwrap()],
        tools,
        &cancel,
        &|_, _, _| panic!("Eine Audioquelle wurde als Ausgabe angenommen"),
        &mut conflicting,
    )
    .unwrap_err();
    assert!(
        error.contains("Ausgabeziel ist eine Audioquelle"),
        "{error}"
    );
    assert!(conflicting.is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), original_source);

    let output = dir.path().join("direkt.m4b");
    let mut published = Vec::new();
    hbk_media::encode(
        &book,
        &[Destination::snapshot(&output).unwrap()],
        tools,
        &cancel,
        &|phase, _, _| assert_ne!(phase, "decoding"),
        &mut published,
    )
    .unwrap();
    let original = std::fs::read(&output).unwrap();
    assert_eq!(published, [output.clone()]);
    published.clear();
    assert!(hbk_media::encode(
        &book,
        &[Destination::snapshot(&output).unwrap()],
        tools,
        &cancel,
        &|phase, _, _| {
            if phase == "encoding" {
                cancel.store(true, std::sync::atomic::Ordering::Release);
            }
        },
        &mut published,
    )
    .is_err());
    assert_eq!(std::fs::read(&output).unwrap(), original);
    assert!(published.is_empty());
}

#[test]
#[ignore = "Benötigt FFmpeg und ffprobe im Ordner HBK_MEDIA_TEST_TOOLS."]
fn parallel_302_kapitel_mit_tonwechseln() {
    let dir = tempfile::tempdir().unwrap();
    let tools = std::env::var_os("HBK_MEDIA_TEST_TOOLS").expect("Medienwerkzeuge");
    let tools = Path::new(&tools);
    let cancel = AtomicBool::new(false);
    let frequencies = [440, 660, 880];
    let lengths = [181, 197, 211];
    let sources = frequencies.map(|frequency| {
        let path = dir.path().join(format!("{frequency}-Über.wav"));
        write_wave(&path, frequency, 4);
        let sha256 = fingerprint(&path, &cancel).unwrap();
        (path, sha256)
    });
    let mut starts = Vec::new();
    let mut elapsed = 0;
    let chapters = (0..302)
        .map(|index| {
            let slot = index % 3;
            let (source, sha256) = &sources[slot];
            starts.push(elapsed);
            elapsed += lengths[slot];
            Chapter {
                id: format!("Kapitel {}", index + 1),
                source_id: format!("Quelle {slot}"),
                source: source.clone(),
                read_source: source.clone(),
                start: 0.1,
                duration: f64::from(lengths[slot]) / 1000.0,
                title: format!("Kapitel {} – Über & unter", index + 1),
                sha256: sha256.clone(),
            }
        })
        .collect();
    let book = Book {
        chapters,
        ..Default::default()
    };
    let output = dir.path().join("302.m4b");
    let mut published = Vec::new();
    hbk_media::encode(
        &book,
        &[Destination::snapshot(&output).unwrap()],
        tools,
        &cancel,
        &|_, _, _| {},
        &mut published,
    )
    .unwrap();
    assert_eq!(published, [output.clone()]);
    let exe = if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    };
    let reported = Command::new(tools.join(exe))
        .args(["-v", "error", "-show_chapters", "-of", "json"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(reported.status.success());
    let reported: Value = serde_json::from_slice(&reported.stdout).unwrap();
    let markers = reported["chapters"].as_array().unwrap();
    assert_eq!(markers.len(), 302);
    let exe = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let decoded = Command::new(tools.join(exe))
        .args(["-v", "error", "-xerror", "-i"])
        .arg(&output)
        .args(["-map", "0:a:0", "-f", "s16le", "-"])
        .output()
        .unwrap();
    assert!(decoded.status.success());
    assert!((decoded.stdout.len() as i64 / 2 - i64::from(elapsed) * 32).abs() <= 2048);
    for index in [0, 151, 301] {
        let marker = &markers[index];
        assert_eq!(marker["tags"]["title"], book.chapters[index].title);
        let start = marker["start_time"]
            .as_str()
            .unwrap()
            .parse::<f64>()
            .unwrap();
        assert!((start * 1000.0 - f64::from(starts[index])).abs() <= 1.1);
        let offset = starts[index] as usize * 32;
        // Prüft beiderseits ausgewählter Marken auf den erwarteten Ton,
        // mit 5 ms Abstand zur verlustbehafteten AAC-Überblendung.
        assert_tone(&decoded.stdout, offset + 160, frequencies, index % 3);
        if index != 0 {
            assert_tone(&decoded.stdout, offset - 480, frequencies, (index - 1) % 3);
        }
    }
}

fn assert_tone(bytes: &[u8], offset: usize, frequencies: [u32; 3], expected: usize) {
    let window = 320;
    let samples = bytes[offset * 2..(offset + window) * 2]
        .chunks_exact(2)
        .map(|pair| f64::from(i16::from_le_bytes([pair[0], pair[1]])))
        .collect::<Vec<_>>();
    let energy = frequencies.map(|frequency| {
        let (cos, sin) =
            samples
                .iter()
                .enumerate()
                .fold((0.0, 0.0), |(cos, sin), (index, sample)| {
                    let phase = std::f64::consts::TAU * f64::from(frequency) * index as f64
                        / f64::from(RATE);
                    (cos + sample * phase.cos(), sin + sample * phase.sin())
                });
        (cos * cos + sin * sin) / (window * window) as f64
    });
    assert!(energy[expected] > 4e6, "{offset}: {energy:?}");
    assert!(
        energy.iter().enumerate().all(|(index, energy_other)| {
            index == expected || energy[expected] > 3.0 * energy_other
        }),
        "{offset}: {energy:?}"
    );
}

fn write_wave(path: &Path, frequency: u32, seconds: u32) {
    let mut output = std::fs::File::create(path).unwrap();
    let samples = seconds * RATE;
    let bytes = 2 * samples;
    output.write_all(b"RIFF").unwrap();
    output.write_all(&(36 + bytes).to_le_bytes()).unwrap();
    output.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x01\0").unwrap();
    output.write_all(&RATE.to_le_bytes()).unwrap();
    output.write_all(&(2 * RATE).to_le_bytes()).unwrap();
    output.write_all(b"\x02\0\x10\0data").unwrap();
    output.write_all(&bytes.to_le_bytes()).unwrap();
    let pcm: Vec<u8> = (0..samples)
        .flat_map(|index| {
            let phase =
                std::f64::consts::TAU * f64::from(frequency) * f64::from(index) / f64::from(RATE);
            ((6000.0 * phase.sin()).round() as i16).to_le_bytes()
        })
        .collect();
    output.write_all(&pcm).unwrap();
}
