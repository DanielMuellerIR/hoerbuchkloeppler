use super::*;
use hbk_book::{Chapter, Metadata};
use hbk_platform::run;
use uuid::Uuid;

pub(super) struct Analysis {
    pub chapters: Vec<Chapter>,
    pub artwork: Option<u64>,
    tags: Value,
    language: String,
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|x| x.is_finite())
}

fn tag(object: &Value, names: &[&str]) -> String {
    names
        .iter()
        .find_map(|name| {
            object
                .as_object()?
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .and_then(|(_, v)| v.as_str().or_else(|| v[0].as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default()
        .into()
}

// Eine vorhandene, aber unvollständige Kapitelspur darf nicht unbemerkt verschwinden.
fn timeline(marks: &[Value], total: f64) -> Result<Vec<(f64, f64, String)>, String> {
    let mut end = 0.;
    let mut result = Vec::new();
    for (i, mark) in marks.iter().enumerate() {
        let start = number(&mark["start_time"]).ok_or("Kapitelanfang fehlt.")?;
        let last = i + 1 == marks.len();
        let finish = number(&mark["end_time"])
            .or_else(|| last.then_some(total))
            .ok_or("Kapitelende fehlt.")?;
        if start < 0.
            || (start - end).abs() > 0.25
            || finish <= start
            || finish <= end
            || (last && ((finish - total).abs() > 0.25 || total <= end))
        {
            return Err(format!("Ungültige Kapitelgrenzen bei Kapitel {}.", i + 1));
        }
        let title = tag(&mark["tags"], &["title"]);
        let next = if last { total } else { finish };
        result.push((
            end,
            next - end,
            if title.is_empty() {
                format!("Kapitel {}", i + 1)
            } else {
                title
            },
        ));
        end = next;
    }
    Ok(result)
}

fn decoded_duration(path: &Path, tools: &Path, cancel: &AtomicBool) -> Result<f64, String> {
    // MP3 ohne Xing-Header kann eine geschätzte Dauer aus der Bitrate des
    // Dateianfangs melden. Die dekodierten Samples liefern die Dauer auch
    // bei Bitratenwechseln und berücksichtigen vorhandene Gapless-Angaben.
    let output = run(
        Command::new(program(tools, "ffmpeg"))
            .args([
                "-nostdin",
                "-v",
                "error",
                "-xerror",
                "-nostats",
                "-stats_period",
                "30",
                "-progress",
                "pipe:1",
                "-threads",
                "1",
                "-protocol_whitelist",
                "file,pipe",
                "-i",
            ])
            .arg(path)
            .args([
                "-map",
                "0:a:0",
                "-af",
                "asetpts=N/SR/TB",
                "-c:a",
                "pcm_s16le",
                "-f",
                "null",
                "-",
            ]),
        cancel,
        Duration::from_secs(600),
        128 * 1024,
    )
    .map_err(|error| format!("Audiodauer konnte nicht dekodiert werden: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Audiodauer konnte nicht dekodiert werden: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let progress = String::from_utf8_lossy(&output.stdout);
    let micros = progress
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("out_time_us=")?.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .ok_or("Dekodierte Audiodauer fehlt.")?;
    Ok(micros as f64 / 1_000_000.0)
}

pub(super) fn analyze(
    input: &Input,
    tools: &Path,
    cancel: &AtomicBool,
) -> Result<Analysis, String> {
    let path = &input.read;
    let before = path.metadata().map_err(|e| e.to_string())?;
    let out = run(
        Command::new(program(tools, "ffprobe"))
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file,pipe",
                "-show_streams",
                "-show_format",
                "-show_chapters",
                "-of",
                "json",
                "-i",
            ])
            .arg(path),
        cancel,
        Duration::from_secs(90),
        16 * 1024 * 1024,
    )?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let mut data: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let streams = data["streams"]
        .as_array()
        .ok_or("Fehlende Medieninformationen.")?;
    let audio = streams
        .iter()
        .find(|v| v["codec_type"] == "audio")
        .ok_or("Keine Tonspur.")?;
    let audio_duration = number(&audio["duration"]).filter(|value| *value > 0.0);
    // Die Containerdauer umfasst auch längere Video- und Datenspuren.
    let total = match (audio["codec_name"].as_str(), audio_duration) {
        (Some("mp3"), _) | (_, None) => decoded_duration(path, tools, cancel)?,
        (_, Some(duration)) => duration,
    };
    if total * 1000.0 >= i64::MAX as f64 {
        return Err("Audiodauer überschreitet die darstellbare Zeitachse.".into());
    }
    // Symlinks und ihr Ziel können verschiedene Endungen haben.
    let container = data["format"]["format_name"].as_str().is_some_and(|names| {
        names
            .split(',')
            .any(|name| matches!(name, "mov" | "mp4" | "m4a" | "m4b"))
    });
    if container && audio["codec_name"] == "aac" {
        if let (Some(rate), Some(frames)) =
            (number(&audio["sample_rate"]), number(&audio["nb_frames"]))
        {
            let missing = frames * 1024. - number(&audio["duration"]).unwrap_or(total) * rate;
            let wrap = 4_294_967_296.;
            if missing > wrap / 2. && (missing - (missing / wrap).round() * wrap).abs() <= 4096. {
                return Err("AAC-Dauer läuft bei 2³² Samples über.".into());
            }
        }
    }
    let source_id = Uuid::new_v4().to_string();
    let sha256 = hbk_book::fingerprint(path, cancel)?;
    let after = path.metadata().map_err(|e| e.to_string())?;
    if before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
        || dunce::canonicalize(&input.source).as_ref().ok() != Some(path)
    {
        return Err("Die Quelle wurde bei der Analyse verändert.".into());
    }
    let artwork = streams
        .iter()
        .find(|s| s["disposition"]["attached_pic"] == 1)
        .and_then(|v| v["index"].as_u64());
    let language = tag(&audio["tags"], &["language"]);
    let mut sections = if container {
        timeline(
            data["chapters"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
            total,
        )?
    } else {
        Vec::new()
    };
    let tags = data["format"]["tags"].take();
    if sections.is_empty() {
        let mut title = tag(&tags, &["title"]);
        if title.is_empty() {
            title = input
                .source
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
        }
        sections.push((0., total, title));
    }
    let chapters = sections
        .into_iter()
        .map(|(start, duration, title)| Chapter {
            source: input.source.clone(),
            read_source: path.clone(),
            id: Uuid::new_v4().to_string(),
            source_id: source_id.clone(),
            sha256: sha256.clone(),
            start,
            duration,
            title,
        })
        .collect();
    Ok(Analysis {
        chapters,
        artwork,
        tags,
        language,
    })
}

pub(super) fn metadata(
    input: &Input,
    part: &Analysis,
    tools: &Path,
    cancel: &AtomicBool,
) -> Result<(Metadata, Value), String> {
    let info = run(
        Command::new(program(tools, "mediainfo"))
            .arg("--Output=JSON")
            .arg(&input.read),
        cancel,
        Duration::from_secs(15),
        4 * 1024 * 1024,
    )
    .ok()
    .filter(|o| o.status.success())
    .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok());
    check(cancel)?;
    let general = info.as_ref().and_then(|v| {
        v["media"]["track"]
            .as_array()?
            .iter()
            .find(|v| v["@type"] == "General")
    });
    let tags = &part.tags;
    let candidates = |keys: &[(&str, &str)]| {
        let mut list = Vec::<Value>::new();
        for &(name, fallback) in keys {
            let mut value = general.map(|v| tag(v, &[name])).unwrap_or_default();
            if value.is_empty() {
                value = tag(tags, &[fallback]);
            }
            if !value.is_empty() && !list.iter().any(|v| v["value"] == value) {
                list.push(json!({"key":name,"value":value,"type":"Medieninformationen"}));
            }
        }
        list
    };
    let titles = candidates(&[("Album", "album"), ("Title", "title")]);
    let authors = candidates(&[("Performer", "artist"), ("Album_Performer", "album_artist")]);
    let first = |values: &[Value]| {
        values
            .first()
            .and_then(|v| v["value"].as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let mut language = tag(tags, &["language"]);
    if language.is_empty() && part.language != "und" {
        language = part.language.clone();
    }
    let volume = tag(
        tags,
        &["volume_number", "disc", "discnumber", "disk", "series_part"],
    );
    let metadata = Metadata {
        title: first(&titles),
        author: first(&authors),
        language,
        narrator: tag(
            tags,
            &["narrator", "narration", "reader", "composer", "TCOM"],
        ),
        series: tag(tags, &["series", "grouping", "TIT1"]),
        volume_number: volume
            .split('/')
            .next()
            .and_then(|s| s.trim().parse::<u16>().ok())
            .filter(|n| *n > 0)
            .map(|n| n.to_string())
            .unwrap_or_default(),
        ..Metadata::default()
    };
    Ok((metadata, json!({"title":titles,"author":authors})))
}

pub(super) fn extract(
    input: &Input,
    tools: &Path,
    cancel: &AtomicBool,
    stream: u64,
) -> Option<Vec<u8>> {
    let out = run(
        Command::new(program(tools, "ffmpeg"))
            .args([
                "-nostdin",
                "-v",
                "error",
                "-protocol_whitelist",
                "file,pipe",
                "-i",
            ])
            .arg(&input.read)
            .args([
                "-map",
                &format!("0:{stream}"),
                "-frames:v",
                "1",
                "-c:v",
                "copy",
                "-f",
                "image2pipe",
                "pipe:1",
            ]),
        cancel,
        Duration::from_secs(30),
        MAX_COVER + 65536,
    )
    .ok()?;
    if !out.status.success() {
        return None;
    }
    decode_cover(&out.stdout).ok()?;
    Some(out.stdout)
}

#[test]
fn marks_are_contiguous() {
    let marks = [
        json!({"start_time":"0","end_time":"1.0"}),
        json!({"start_time":"1.00001","end_time":"2.0","tags":{"title":"Ende"}}),
    ];
    assert_eq!(
        timeline(&marks, 2.01).unwrap()[1],
        (1., 2.01 - 1., "Ende".to_string())
    );
    assert!(timeline(&marks, 5.).is_err());
}

#[test]
fn import_uses_playable_audio_duration() {
    let Some(tools) = std::env::var_os("HBK_TEST_TOOLS") else {
        return;
    };
    let tools = Path::new(&tools);
    let cancel = AtomicBool::new(false);
    let temp = tempfile::tempdir().unwrap();

    let generate = |name, args: &[&str]| {
        let path = temp.path().join(name);
        let output = run(
            Command::new(program(tools, "ffmpeg"))
                .args(["-nostdin", "-v", "error"])
                .args(args)
                .arg(&path),
            &cancel,
            Duration::from_secs(30),
            64 * 1024,
        )
        .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Input {
            read: dunce::canonicalize(&path).unwrap(),
            source: path,
        }
    };

    let mp4 = generate(
        "Video.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=16x16:d=3",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=300:duration=1",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
        ],
    );
    let movie = analyze(&mp4, tools, &cancel).unwrap();
    assert!((movie.chapters[0].duration - 1.0).abs() < 0.02);

    let mp3 = generate(
        "Ohne-Xing.mp3",
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=300:duration=2",
            "-f",
            "lavfi",
            "-i",
            "anoisesrc=duration=8:sample_rate=44100:seed=1",
            "-filter_complex",
            "[0:a][1:a]concat=n=2:v=0:a=1",
            "-c:a",
            "libmp3lame",
            "-q:a",
            "2",
            "-write_xing",
            "0",
        ],
    );
    let audio = analyze(&mp3, tools, &cancel).unwrap();
    assert!((audio.chapters[0].duration - 10.0).abs() < 0.07);
    assert!(decoded_duration(&mp3.read, tools, &AtomicBool::new(true)).is_err());
}
