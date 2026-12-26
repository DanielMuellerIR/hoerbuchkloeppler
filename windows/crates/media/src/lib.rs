//! FFmpeg-Ausgabe mit gemeinsamer Zeitachse und Prüfung vor der Übernahme.

mod parallel;
mod workspace;

use hbk_book::{Book, Chapter, Settings};
use hbk_platform::{run, Destination};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const TOOL_TIMEOUT: Duration = Duration::from_secs(8 * 60 * 60);
const CAPTURE_LIMIT: usize = 32 * 1024 * 1024;
const FRAME: u64 = 1024;
const CHAPTER_FILE: &str = "chapters.txt";

struct Media<'a> {
    tools: &'a Path,
    work: &'a Path,
    settings: Settings,
    cancel: &'a AtomicBool,
}

enum Input<'a> {
    Direct(&'a Path),
    Concat(&'a Path),
    Adts(&'a Path),
}

impl Input<'_> {
    fn apply(&self, command: &mut Command, rate: u32) {
        match self {
            Self::Direct(path) => {
                command.arg("-i").arg(path);
            }
            Self::Concat(path) => {
                command.args(["-f", "concat"]).arg("-i").arg(path);
            }
            Self::Adts(path) => {
                // Der erste AAC-Rahmen dient dem Decoder als Vorlauf. Die
                // MP4-Edit-Liste blendet seine 1024 Samples aus.
                command
                    .args(["-copyts", "-itsoffset"])
                    .arg(format!("{:.9}", -(FRAME as f64) / f64::from(rate)))
                    .arg("-i")
                    .arg(path);
            }
        }
    }
}

impl Media<'_> {
    fn command(&self, program: &str) -> Command {
        let name = if cfg!(windows) {
            format!("{program}.exe")
        } else {
            program.to_owned()
        };
        let mut command = Command::new(self.tools.join(name));
        command.current_dir(self.work);
        command
    }

    fn ffmpeg(&self) -> Command {
        let mut command = self.command("ffmpeg");
        command.args([
            "-nostdin",
            "-hide_banner",
            "-nostats",
            "-v",
            "error",
            "-xerror",
            "-y",
        ]);
        command
    }

    fn probe(&self, path: &Path, fields: &[&str]) -> Result<Value, String> {
        let mut command = self.command("ffprobe");
        command
            .args(["-v", "error"])
            .args(fields)
            .args(["-of", "json"])
            .arg(path);
        let output = self.execute(&mut command)?;
        serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("Ungültige ffprobe-Ausgabe: {error}"))
    }

    fn execute(&self, command: &mut Command) -> Result<Output, String> {
        check_cancel(self.cancel)?;
        let output = run(command, self.cancel, TOOL_TIMEOUT, CAPTURE_LIMIT)?;
        if output.status.success() {
            Ok(output)
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let shortened = stderr.lines().rev().take(6).collect::<Vec<_>>();
            Err(format!(
                "Medienwerkzeug meldet {}: {}",
                output.status,
                shortened.join(" | ")
            ))
        }
    }

    fn channels(&self) -> u32 {
        if self.settings.is_mono {
            1
        } else {
            2
        }
    }

    fn sample_rate(&self) -> u32 {
        self.settings.sample_rate
    }

    fn format_pcm(&self, command: &mut Command) {
        command.arg("-ar").arg(self.sample_rate().to_string());
        command.arg("-ac").arg(self.channels().to_string());
    }

    fn format_aac(&self, command: &mut Command) {
        self.format_pcm(command);
        command.args(["-c:a", "aac", "-profile:a", "aac_low", "-b:a"]);
        command.arg(&self.settings.bitrate);
    }

    fn direct_source<'a>(
        &self,
        book: &'a Book,
        groups: &[Range<usize>],
    ) -> Result<Option<&'a Path>, String> {
        let [group] = groups else { return Ok(None) };
        let chapters = &book.chapters[group.clone()];
        let path = &chapters[0].read_source;
        let mut end = 0.0;
        for chapter in chapters {
            if &chapter.read_source != path || (end - chapter.start).abs() > 0.000_001 {
                return Ok(None);
            }
            end = chapter.start + chapter.duration;
        }
        let info = self.probe(
            path,
            &["-select_streams", "a:0", "-show_entries", "stream=duration"],
        )?;
        let stream_duration = number(&info["streams"][0]["duration"]);
        let full = stream_duration.is_some_and(|duration| (duration - end).abs() <= 0.001);
        Ok(full.then_some(path))
    }

    fn cut(&self, chapter: &Chapter, index: usize) -> Result<(), String> {
        let mut command = self.ffmpeg();
        command
            .arg("-ss")
            .arg(format!("{:.9}", chapter.start))
            .arg("-i")
            .arg(&chapter.read_source)
            .args([
                "-map",
                "0:a:0",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-t",
            ])
            .arg(format!("{:.9}", chapter.duration));
        self.format_pcm(&mut command);
        command
            .args(["-c:a", "pcm_s16le", "-rf64", "auto"])
            .arg(cut_name(index));
        self.execute(&mut command)?;
        Ok(())
    }

    fn concat(&self, filename: &str, range: Range<usize>) -> Result<PathBuf, String> {
        let mut list = String::from("ffconcat version 1.0\n");
        for index in range {
            writeln!(list, "file '{}'", cut_name(index)).map_err(io_error)?;
        }
        let path = self.work.join(filename);
        fs::write(&path, list).map_err(io_error)?;
        // ffconcat interpretiert den Präfix eines absoluten Windows-Pfads
        // als URL. Liste und Schnitte liegen im selben privaten Arbeitsordner.
        Ok(PathBuf::from(filename))
    }

    fn measure(&self, input: Input<'_>) -> Result<(f64, f64), String> {
        let mut command = self.ffmpeg();
        command.args(["-v", "info"]);
        input.apply(&mut command, self.sample_rate());
        let layout = if self.settings.is_mono {
            "mono"
        } else {
            "stereo"
        };
        command.args(["-map", "0:a:0", "-af"]);
        command.arg(format!(
            "aformat=sample_rates={}:channel_layouts={layout},asetpts=N/SR/TB,loudnorm=I=-18:TP=-1:LRA=50:print_format=json",
            self.sample_rate(),
        ));
        command.args(["-f", "null", "-"]);
        let output = self.execute(&mut command)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        let (start, end) = stderr
            .rfind('{')
            .zip(stderr.rfind('}'))
            .filter(|(start, end)| start < end)
            .ok_or("FFmpeg lieferte keinen Lautheitsmesswert.")?;
        let values: Value = serde_json::from_str(&stderr[start..=end]).map_err(io_error)?;
        let integrated = number(&values["input_i"]).ok_or("Buchlautheit fehlt.")?;
        let peak = number(&values["input_tp"]).ok_or("True Peak fehlt.")?;
        if !integrated.is_finite() || !peak.is_finite() {
            return Err("Für das Audiomaterial liegt kein endlicher Lautheitsmesswert vor.".into());
        }
        Ok((integrated, peak))
    }

    fn mux(
        &self,
        input: Input<'_>,
        chapter_marks: &[(i64, i64, String)],
        cover: Option<&Path>,
        gain: f64,
        book: &Book,
        target: &Path,
    ) -> Result<(), String> {
        let mut command = self.ffmpeg();
        input.apply(&mut command, self.sample_rate());
        command.arg("-i").arg(self.work.join(CHAPTER_FILE));
        if let Some(path) = cover {
            // Der generische Bild-Demuxer behandelt Fragezeichen in Windows-
            // Langpfaden als Muster. Genau ein geprüftes Bild einlesen.
            let format = if book
                .cover
                .as_deref()
                .is_some_and(|b| b.starts_with(b"\x89PNG"))
            {
                "png_pipe"
            } else {
                "jpeg_pipe"
            };
            command
                .args(["-f", format, "-i"])
                .arg(path.file_name().unwrap());
        }
        command.args(["-map", "0:a:0", "-map_metadata", "1", "-map_chapters", "1"]);
        match input {
            Input::Adts(_) => {
                command.args(["-c:a", "copy", "-avoid_negative_ts", "disabled"]);
            }
            _ => {
                self.format_aac(&mut command);
                command
                    .arg("-af")
                    .arg(format!("asetpts=N/SR/TB,volume={gain}dB"));
            }
        }
        if cover.is_some() {
            command.args([
                "-map",
                "2:v:0",
                "-c:v",
                "copy",
                "-disposition:v:0",
                "attached_pic",
            ]);
        }
        let tags = &book.metadata;
        let language = hbk_book::output_language(&tags.language)?;
        for (key, value) in [
            ("title", tags.title.as_str()),
            ("album", &tags.title),
            ("artist", &tags.author),
            ("genre", &tags.genre),
            ("composer", &tags.narrator),
            ("grouping", &tags.series),
            ("disc", &tags.volume_number),
            ("language", &language),
        ] {
            command.arg("-metadata").arg(format!("{key}={value}"));
        }
        command
            .arg("-metadata:s:a:0")
            .arg(format!("language={language}"));
        // Explizit 1 kHz setzen. Sonst kann FFmpeg für die Kapitelspur
        // die ADTS-Zeitbasis von 28.224 MHz übernehmen; ein längeres
        // Kapitel überschreitet dann die erlaubte Paketdauer.
        // Der Nero-Zusatzindex speichert Anzahl und UTF-8-Länge in je
        // einem Byte. Bei Überlänge bleibt die vollständige QuickTime-Spur.
        let flags = if chapter_marks.len() > usize::from(u8::MAX)
            || chapter_marks
                .iter()
                .any(|(_, _, title)| title.len() > usize::from(u8::MAX))
        {
            "+faststart+disable_chpl"
        } else {
            "+faststart"
        };
        command
            .args(["-movie_timescale", "1000", "-movflags", flags, "-f", "ipod"])
            .arg(target);
        self.execute(&mut command)?;
        Ok(())
    }

    fn verify(
        &self,
        path: &Path,
        expected: &[(i64, i64, String)],
        cover: bool,
        expected_duration: f64,
    ) -> Result<(), String> {
        verify_index(path)?;
        let info = self.probe(path, &["-show_streams", "-show_chapters"])?;
        let streams = info["streams"]
            .as_array()
            .ok_or("FFprobe lieferte keine Streams.")?;
        let audio = streams
            .iter()
            .find(|stream| stream["codec_type"] == "audio")
            .ok_or("Der Audio-Stream fehlt in der Ausgabedatei.")?;
        if audio["codec_name"] != "aac"
            || audio["profile"] != "LC"
            || number(&audio["sample_rate"]) != Some(f64::from(self.sample_rate()))
            || audio["channels"].as_u64() != Some(u64::from(self.channels()))
        {
            return Err("Unerwartetes AAC-Format in der Ausgabedatei.".into());
        }
        let actual_duration = number(&audio["duration"]).ok_or("Die Audiodauer fehlt.")?;
        let tolerance = (2 * FRAME + expected.len() as u64) as f64 / f64::from(self.sample_rate());
        if (actual_duration - expected_duration).abs() > tolerance {
            return Err(format!(
                "Audiodauer {actual_duration:.6} s, erwartet {expected_duration:.6} s."
            ));
        }
        let attached = streams.iter().any(|stream| {
            stream["codec_type"] == "video" && stream["disposition"]["attached_pic"] == 1
        });
        if attached != cover {
            return Err("Das eingebettete Cover entspricht dem Exportauftrag nicht.".into());
        }
        let chapters = info["chapters"]
            .as_array()
            .ok_or("Kapitel fehlen in der Ausgabedatei.")?;
        if chapters.len() != expected.len() {
            return Err(format!(
                "{} Kapitel gespeichert, {} erwartet.",
                chapters.len(),
                expected.len()
            ));
        }
        for (index, ((start, end, title), actual)) in expected.iter().zip(chapters).enumerate() {
            let same_time = |key: &str, milliseconds: i64| {
                number(&actual[key])
                    .is_some_and(|value| (value - milliseconds as f64 / 1000.0).abs() <= 0.0011)
            };
            // Der letzte END-Wert kann beim MOV-Track bis zum Audioende reichen.
            let end_tolerance = if index + 1 == chapters.len() {
                tolerance
            } else {
                0.0011
            };
            let same_end = number(&actual["end_time"])
                .is_some_and(|value| (value - *end as f64 / 1000.0).abs() <= end_tolerance);
            if actual["tags"]["title"].as_str().unwrap_or_default() != title
                || !same_time("start_time", *start)
                || !same_end
            {
                return Err(format!(
                    "Kapitel {} erwartet {start}–{end} ms ({title:?}), gefunden {}–{} s ({}).",
                    index + 1,
                    actual["start_time"],
                    actual["end_time"],
                    actual["tags"]["title"]
                ));
            }
        }
        let mut command = self.ffmpeg();
        command
            .arg("-i")
            .arg(path)
            .args(["-map", "0:a:0", "-af"])
            .arg(format!("asettb=1/{},asetpts=N", self.sample_rate()))
            .args(["-progress", "pipe:1", "-f", "null", "-"]);
        let decoded = self.execute(&mut command)?;
        let decoded_seconds = String::from_utf8_lossy(&decoded.stdout)
            .lines()
            .rev()
            .filter_map(|line| line.strip_prefix("out_time_us=")?.parse::<u64>().ok())
            .next()
            .ok_or("Das dekodierte Audioende fehlt.")? as f64
            / 1_000_000.0;
        if (decoded_seconds - expected_duration).abs() > tolerance {
            return Err(format!(
                "Dekodierte Audiodauer {decoded_seconds:.6} s, erwartet {expected_duration:.6} s."
            ));
        }
        Ok(())
    }
}

pub fn encode(
    book: &Book,
    targets: &[Destination],
    tools: &Path,
    cancel: &AtomicBool,
    progress: &(dyn Fn(&str, f64, &str) + Sync),
    published: &mut Vec<PathBuf>,
) -> Result<(), String> {
    check_cancel(cancel)?;
    let groups = book.groups();
    if groups.is_empty() || groups.len() != targets.len() {
        return Err("Der Export benötigt zu jeder Kapitelgruppe eine Zieldatei.".into());
    }
    validate_sources(book, cancel)?;
    reject_source_targets(book, targets)?;
    let stages = targets
        .iter()
        .map(Destination::stage)
        .collect::<Result<Vec<_>, _>>()?;
    let workspace = workspace::Workspace::create().map_err(io_error)?;
    let tools = tools.canonicalize().map_err(io_error)?;
    let media = Media {
        tools: &tools,
        work: workspace.path(),
        settings: book.settings.normalized(),
        cancel,
    };
    let direct = media.direct_source(book, &groups)?;
    let total = book.chapters.len();
    let mut gain = 0.0;
    let analyze = media.settings.analyze_loudness || media.settings.normalize_loudness;
    let workers = media.settings.effective_worker_limit();
    if direct.is_none() {
        for (batch, chapters) in book.chapters.chunks(workers).enumerate() {
            parallel::each(chapters.iter().enumerate(), |(slot, chapter)| {
                media.cut(chapter, batch * workers + slot)
            })?;
            let fraction = ((batch * workers + chapters.len()) as f64 / total as f64) * 0.30;
            progress("decoding", fraction, "");
        }
    }
    if analyze {
        progress("measuring_loudness", 0.30, "Buchlautheit messen");
        let measured = match direct {
            Some(path) => media.measure(Input::Direct(path)),
            None => media.measure(Input::Concat(&media.concat("book.ffconcat", 0..total)?)),
        };
        match measured {
            Ok((integrated, peak)) => {
                if media.settings.normalize_loudness {
                    gain = f64::min(-18.0 - integrated, -1.0 - peak);
                }
                progress("measuring_loudness", 0.35, &format!(
                    "Buchlautheit: {integrated} LUFS, True Peak: {peak} dBTP; gemeinsamer Gain: {gain:.3} dB"
                ));
            }
            Err(error) if !media.settings.normalize_loudness && !cancel.load(Ordering::Acquire) => {
                progress(
                    "measuring_loudness",
                    0.35,
                    &format!("Lautheitsanalyse fehlgeschlagen: {error}"),
                );
            }
            Err(error) => return Err(error),
        }
    }
    let cover = if let Some(bytes) = book.cover.as_ref().filter(|_| !book.cover_suppressed) {
        let path = media.work.join("cover.img");
        fs::write(&path, bytes).map_err(io_error)?;
        Some(path)
    } else {
        None
    };
    for (index, ((group, destination), stage)) in groups.iter().zip(targets).zip(stages).enumerate()
    {
        check_cancel(cancel)?;
        let fraction = 0.35 + 0.65 * index as f64 / groups.len() as f64;
        progress("encoding", fraction, "FFmpeg AAC-LC mit Zielbitrate (CBR)");
        let chapters = &book.chapters[group.clone()];
        let (text, expected) = chapter_metadata(chapters)?;
        fs::write(media.work.join(CHAPTER_FILE), text).map_err(io_error)?;
        let list;
        let adts;
        let input = match direct {
            Some(path) => Input::Direct(path),
            None => {
                list = media.concat("group.ffconcat", group.clone())?;
                if media.settings.use_parallel_encoding {
                    adts = parallel::encode(&media, &list, gain, workers)?;
                    Input::Adts(&adts)
                } else {
                    Input::Concat(&list)
                }
            }
        };
        if matches!(input, Input::Adts(_)) {
            progress("muxing", fraction, "AAC-Blöcke zusammenfügen");
        }
        media.mux(input, &expected, cover.as_deref(), gain, book, stage.path())?;
        if media.settings.use_parallel_encoding && direct.is_none() {
            fs::remove_file(media.work.join("group.aac")).map_err(io_error)?;
        }
        let duration = chapters.iter().map(|chapter| chapter.duration).sum();
        media.verify(stage.path(), &expected, cover.is_some(), duration)?;
        // Nur tatsächlich veröffentlichte Gruppen melden. Zwischen Lesen und
        // Übernahme kommen sowohl Quelländerungen als auch Abbruch in Frage.
        validate_sources(book, cancel)?;
        reject_source_targets(book, std::slice::from_ref(destination))?;
        check_cancel(cancel)?;
        stage.commit()?;
        published.push(destination.path().to_owned());
        progress(
            "muxing",
            0.35 + 0.65 * (index + 1) as f64 / groups.len() as f64,
            "",
        );
    }
    Ok(())
}

fn reject_source_targets(book: &Book, targets: &[Destination]) -> Result<(), String> {
    let source_paths: HashSet<_> = book
        .chapters
        .iter()
        .flat_map(|chapter| [&chapter.source, &chapter.read_source])
        .collect();
    let mut known = HashSet::new();
    let mut identities = HashSet::new();
    for path in source_paths {
        let path = path.canonicalize().map_err(io_error)?;
        if known.insert(path.clone()) {
            identities.insert(
                workspace::file_id(&File::open(&path).map_err(io_error)?).map_err(io_error)?,
            );
        }
    }
    for target in targets {
        let path = match target.path().canonicalize() {
            Ok(path) => path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error(error)),
        };
        let id = workspace::file_id(&File::open(&path).map_err(io_error)?).map_err(io_error)?;
        if known.contains(&path) || identities.contains(&id) {
            return Err(format!(
                "Das Ausgabeziel ist eine Audioquelle: {}",
                target.path().display()
            ));
        }
    }
    Ok(())
}

fn validate_sources(book: &Book, cancel: &AtomicBool) -> Result<(), String> {
    let issues = book.issues(cancel)?;
    if let Some(issue) = issues.first() {
        Err(format!("{}: {}", issue.path, issue.reason))
    } else {
        Ok(())
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Abgebrochen.".into())
    } else {
        Ok(())
    }
}

fn cut_name(index: usize) -> String {
    format!("cut-{index}.wav")
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}

fn io_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

type ChapterMarks = Vec<(i64, i64, String)>;

fn chapter_metadata(chapters: &[Chapter]) -> Result<(String, ChapterMarks), String> {
    let mut output = String::from(";FFMETADATA1\n");
    let mut marks = Vec::with_capacity(chapters.len());
    let mut elapsed = 0.0;
    let mut start = 0_i64;
    for chapter in chapters {
        elapsed += chapter.duration;
        let millis = (elapsed * 1000.0).trunc();
        if !millis.is_finite() || millis >= i64::MAX as f64 || millis <= start as f64 {
            return Err(format!("Ungültige Kapitelzeit für {}.", chapter.title));
        }
        let end = millis as i64;
        let title = chapter
            .title
            .replace("\r\n", " ")
            .replace(['\r', '\n'], " ");
        let title = title.trim_matches([' ', '\t']);
        if title.contains('\0') {
            return Err("Ein Kapiteltitel enthält ein Nullzeichen.".into());
        }
        let mut escaped = String::new();
        for ch in title.chars() {
            if matches!(ch, '\\' | '=' | ';' | '#') {
                escaped.push('\\');
            }
            escaped.push(ch);
        }
        // FFmpeg behandelt auch einen maskierten Backslash direkt vor
        // LF als Fortsetzung. NUL endet erst bei der Token-Auswertung und
        // bewahrt dadurch das Zeichen vor der Zeilentrennung.
        if title.ends_with('\\') {
            escaped.push('\0');
        }
        writeln!(
            output,
            "[CHAPTER]\nTIMEBASE=1/1000\nSTART={start}\nEND={end}\ntitle={escaped}"
        )
        .map_err(io_error)?;
        marks.push((start, end, title.to_owned()));
        start = end;
    }
    Ok((output, marks))
}

fn verify_index(path: &Path) -> Result<(), String> {
    let mut file = File::open(path).map_err(io_error)?;
    let length = file.metadata().map_err(io_error)?.len();
    let mut start = 0;
    let mut index = false;
    while start < length {
        let mut header = [0; 8];
        file.read_exact(&mut header).map_err(io_error)?;
        let size = u32::from_be_bytes(header[..4].try_into().expect("vier Bytes"));
        let (size, minimum) = match size {
            0 => (length - start, 8),
            1 => {
                let mut extended = [0; 8];
                file.read_exact(&mut extended).map_err(io_error)?;
                (u64::from_be_bytes(extended), 16)
            }
            size => (u64::from(size), 8),
        };
        if size < minimum || size > length - start {
            return Err("Ungültige MP4-Boxgröße.".into());
        }
        match &header[4..] {
            b"moov" => index = true,
            b"mdat" if index => return Ok(()),
            b"mdat" => break,
            _ => {}
        }
        start += size;
        file.seek(SeekFrom::Start(start)).map_err(io_error)?;
    }
    Err("Der MP4-Index steht nicht vor den Audiodaten.".into())
}
