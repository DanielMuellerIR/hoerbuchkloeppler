mod args;
mod interrupt;
mod output;

use args::{Command, Input, Options};
use hbk_book::{Book, Settings};
use hbk_platform::Destination;
use interrupt::CANCELLED;
use output::Output;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

struct Failure {
    code: i32,
    message: String,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { code: 1, message }
    }
}

fn main() {
    std::process::exit(entry());
}

fn entry() -> i32 {
    let args: Result<Vec<_>, _> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect();
    let Ok(args) = args else {
        return usage("Die Argumente müssen gültiger Unicode sein.");
    };
    if args == ["--hbk-install-health"] {
        return match hbk_import::health() {
            Ok(()) => {
                println!("HBK-HEALTH {}", env!("CARGO_PKG_VERSION"));
                0
            }
            Err(error) => {
                eprintln!("{error}");
                1
            }
        };
    }

    let _guard = match hbk_update::RunGuard::for_current_exe() {
        Ok(guard) => guard,
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };
    let options = match args::parse(args) {
        Ok(Command::Help) => {
            println!("{}", args::HELP);
            return 0;
        }
        Ok(Command::Run(options)) => options,
        Err(error) => return usage(&error),
    };

    let output = Output::new(options.json);
    let mut published = Vec::new();
    let result = interrupt::install()
        .map_err(|error| error.to_string().into())
        .and_then(|_| execute(&options, &output, &mut published));
    output.clear();

    // Ein Signal nach dem letzten erfolgreichen Commit darf das fertige
    // Buch und sein terminales Ereignis nicht mehr in „cancelled“ umwandeln.
    if let Some((code, signal)) = interrupt::signal().filter(|_| result.is_err()) {
        output.log(&format!(
            "⚠️ {signal} empfangen. Lauf wird geordnet abgebrochen …"
        ));
        output.finished("cancelled", &published);
        return code;
    }
    match result {
        Ok(code) => {
            if !options.inspect {
                output.finished("finished", &published);
            }
            code
        }
        Err(error) => {
            if !error.message.is_empty() {
                eprintln!("{}", error.message);
            }
            output.finished("failed", &published);
            error.code
        }
    }
}

fn usage(error: &str) -> i32 {
    eprintln!("Fehler: {error}\nUsage: kloeppler [<options>] [<folder-path>]\n  Siehe 'kloeppler --help'.");
    64
}

fn execute(
    options: &Options,
    output: &Output,
    published: &mut Vec<PathBuf>,
) -> Result<i32, Failure> {
    let path = options.input.first();
    if matches!(options.input, Input::Folder(_)) && !path.is_dir() {
        return Err(format!(
            "Fehler: Der Pfad {} existiert nicht oder ist kein Ordner.",
            path.display()
        )
        .into());
    }
    check_cancel()?;
    let analysis_settings = Settings {
        import_worker_limit: options
            .import_workers
            .unwrap_or_else(|| Settings::default().import_worker_limit),
        is_verbose: options.verbose,
        ..Settings::default()
    };
    let analyze_artwork = options.cover.is_none() && !options.no_cover;
    let progress = |done: usize, total: usize, name: &str| {
        if options.verbose {
            output.log(&format!("[VERBOSE] Quellanalysen {done}/{total}: {name}"));
        }
    };
    let mut book = match &options.input {
        Input::Project(path) => {
            let mut book = Book::load(path)?;
            // Ein Projekt mit unlesbarem Cover lässt sich wie auf dem Mac
            // weiterhin öffnen. Der Inspector meldet dann kein Bild.
            if analyze_artwork {
                hbk_import::prepare_project_cover(&mut book);
            }
            book
        }
        Input::Folder(path) => hbk_import::load_with_artwork(
            std::slice::from_ref(path),
            &analysis_settings,
            &hbk_import::tools_dir()?,
            &CANCELLED,
            &progress,
            analyze_artwork,
        )?,
        Input::Files(paths) => hbk_import::load_with_artwork(
            paths,
            &analysis_settings,
            &hbk_import::tools_dir()?,
            &CANCELLED,
            &progress,
            analyze_artwork,
        )?,
    };
    check_cancel()?;
    if book.chapters.is_empty() {
        return Err("Fehler: Keine gültigen Audiodateien im Ordner gefunden."
            .to_owned()
            .into());
    }
    apply(options, &mut book)?;
    let source = absolute_path(path).map_err(|error| error.to_string())?;
    let fallback = if matches!(options.input, Input::Folder(_)) {
        source.file_name()
    } else {
        source.file_stem()
    };
    let title = if book.metadata.title.is_empty() {
        fallback
            .and_then(|name| name.to_str())
            .unwrap_or("Hoerbuch")
    } else {
        &book.metadata.title
    };
    // Vor jedem schreibenden Schritt und der teuren Prüfung der Quelldateien.
    let project_tools = if !options.inspect && matches!(options.input, Input::Project(_)) {
        Some(hbk_import::export_tools(&CANCELLED)?)
    } else {
        None
    };
    check_cancel()?;
    let base = resolve_output(options.output.as_deref(), &source, title, !options.inspect)?;
    let targets = book.outputs(&base);
    for target in &targets {
        if target
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .len()
            > 255
        {
            return Err(format!(
                "❌ Ausgabe-Dateiname ist länger als 255 UTF-8-Bytes: {}",
                target.display()
            )
            .into());
        }
    }
    let issues = if matches!(options.input, Input::Project(_)) {
        book.issues(&CANCELLED)?
    } else {
        Vec::new()
    };
    check_cancel()?;
    if options.inspect {
        inspect(output, &book, &targets, &issues);
        return Ok(i32::from(!issues.is_empty()));
    }
    if !issues.is_empty() {
        return Err("Projektquellen fehlen oder wurden verändert."
            .to_owned()
            .into());
    }
    let tools = match project_tools {
        Some(dir) => dir,
        None => hbk_import::tools_for(&["ffmpeg", "ffprobe"])?,
    };
    output.started(&targets);
    let snapshots = targets
        .iter()
        .map(|path| Destination::snapshot(path))
        .collect::<Result<Vec<_>, _>>()?;
    output.text("Starte Konvertierung...");
    output.text(if targets.len() == 1 {
        "Zieldatei:"
    } else {
        "Zieldateien:"
    });
    for path in &targets {
        output.text(format!("  {}", path.display()));
    }
    confirm_overwrite(output, &targets, &snapshots, options.force)?;
    check_cancel()?;

    if options.verbose && !output.json && !book.cover_suppressed {
        if let Some(artwork) = book.cover.as_deref().and_then(terminal_cover) {
            output.text(format!(
                "\n--- Cover ASCII Art ---\n{artwork}-----------------------\n"
            ));
        }
    }
    let conversion = output.animate(|| {
        hbk_media::encode(
            &book,
            &snapshots,
            &tools,
            &CANCELLED,
            &|phase, value, message| output.progress(phase, value, message, &targets),
            published,
        )
    });
    output.clear();
    if let Err(message) = conversion {
        if published.len() != targets.len() || !CANCELLED.load(Ordering::SeqCst) {
            if published.is_empty() {
                eprintln!("❌ Vorgang fehlgeschlagen. Es wurde keine gültige Datei erzeugt.");
            } else {
                eprintln!("❌ Vorgang unvollständig. Erfolgreich erzeugte Datei(en):");
                for path in published {
                    eprintln!("  {}", path.display());
                }
            }
            return Err(message.into());
        }
    }
    output.text(if targets.len() == 1 {
        "🎉 Vorgang beendet. Datei:"
    } else {
        "🎉 Vorgang beendet. Dateien:"
    });
    for path in &targets {
        output.text(format!("  {}", path.display()));
    }
    Ok(0)
}

fn apply(options: &Options, book: &mut Book) -> Result<(), Failure> {
    let settings = &mut book.settings;
    settings.use_parallel_encoding = options.parallel.unwrap_or(settings.use_parallel_encoding);
    settings.is_mono = options.mono.unwrap_or(settings.is_mono);
    settings.sample_rate = options.sample_rate.unwrap_or(settings.sample_rate);
    settings.is_verbose |= options.verbose;
    settings.analyze_loudness |= options.analyze_loudness;
    settings.normalize_loudness |= options.normalize_loudness;
    if let Some(value) = options.max_duration {
        settings.max_duration_hours = (value > 0).then_some(value);
    }
    if let Some(value) = options.workers {
        settings.worker_limit = Some(value);
    }
    if let Some(value) = options.import_workers {
        settings.import_worker_limit = value;
    }
    if let Some(value) = &options.bitrate {
        settings.bitrate.clone_from(value);
    }
    for (field, value) in [
        (&mut book.metadata.title, &options.title),
        (&mut book.metadata.author, &options.author),
        (&mut book.metadata.genre, &options.genre),
        (&mut book.metadata.narrator, &options.narrator),
        (&mut book.metadata.series, &options.series),
        (&mut book.metadata.volume_number, &options.volume_number),
        (&mut book.metadata.language, &options.language),
    ] {
        if let Some(value) = value {
            field.clone_from(value);
        }
    }
    if options.no_cover {
        book.cover = None;
        book.cover_suppressed = true;
    } else if let Some(path) = &options.cover {
        book.cover = Some(hbk_import::cover(path)?);
        book.cover_suppressed = false;
    }
    Ok(())
}

fn resolve_output(
    option: Option<&Path>,
    source: &Path,
    title: &str,
    create: bool,
) -> Result<PathBuf, Failure> {
    let filename = || format!("{}.m4b", hbk_import::safe_name(title));
    let Some(option) = option else {
        let parent = source.parent().unwrap_or(source);
        return Ok(resolve_existing_prefix(parent).join(filename()));
    };
    if option.is_dir() {
        let directory = dunce::canonicalize(option).map_err(|error| error.to_string())?;
        return Ok(directory.join(filename()));
    }
    if !option
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".m4b")
    {
        return Err(format!(
            "❌ --output muss ein existierender Ordner oder ein .m4b-Pfad sein: {}",
            option.display()
        )
        .into());
    }
    let path = absolute_path(option).map_err(|error| error.to_string())?;
    let parent = path
        .parent()
        .expect("absoluter Dateipfad hat einen Elternpfad");
    if create {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("❌ Ausgabeordner konnte nicht angelegt werden: {error}"))?;
    }
    Ok(resolve_existing_prefix(parent).join(path.file_name().unwrap_or_default()))
}

fn absolute_path(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    if !path.components().any(|part| part == Component::ParentDir) {
        return Ok(path);
    }
    let mut normalized = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            normalized.pop();
        } else {
            normalized.push(part.as_os_str());
        }
    }
    Ok(normalized)
}

fn resolve_existing_prefix(path: &Path) -> PathBuf {
    // Bei einer Inspektion darf auch ein noch fehlender Ordner in der
    // Vorschau erscheinen. Nur vorhandene Vorfahren physisch auflösen.
    let mut tail = Vec::new();
    for ancestor in path.ancestors() {
        if let Ok(directory) = dunce::canonicalize(ancestor) {
            return tail
                .into_iter()
                .rev()
                .fold(directory, |path, component| path.join(component));
        }
        if let Some(component) = ancestor.file_name() {
            tail.push(component);
        }
    }
    path.to_owned()
}

fn inspect(output: &Output, book: &Book, outputs: &[PathBuf], issues: &[hbk_book::SourceIssue]) {
    let limit = (1_u64 << 32) as f64 / f64::from(book.settings.sample_rate);
    for (group, path) in book.groups().into_iter().zip(outputs) {
        let duration = book.chapters[group]
            .iter()
            .map(|chapter| chapter.duration)
            .sum::<f64>();
        if duration >= limit {
            output.log(&format!(
                "{} erreicht die 32-Bit-Grenze der MP4-Dauer ({:.2} Stunden bei {} Hz). Ältere Player können die Dauer falsch lesen. Bitte die maximale Ausgabedauer verkürzen und überlange Einzelkapitel teilen.",
                path.file_name().unwrap_or_default().to_string_lossy(),
                limit / 3600.0, book.settings.sample_rate));
        }
    }
    if output.json {
        output.line(&book.inspect(outputs, issues));
    } else {
        let duration: f64 = book.chapters.iter().map(|chapter| chapter.duration).sum();
        output.text(format!(
            "{} Kapitel, {duration:?} Sekunden",
            book.chapters.len()
        ));
        for path in outputs {
            output.text(path.display().to_string());
        }
        for issue in issues {
            output.text(format!("{}: {}", issue.reason, issue.path));
        }
    }
}

fn check_cancel() -> Result<(), Failure> {
    if CANCELLED.load(Ordering::SeqCst) {
        return Err(String::new().into());
    }
    Ok(())
}

fn confirm_overwrite(
    output: &Output,
    targets: &[PathBuf],
    snapshots: &[Destination],
    force: bool,
) -> Result<(), Failure> {
    let existing = targets
        .iter()
        .zip(snapshots)
        .filter(|(_, snapshot)| snapshot.exists())
        .filter_map(|(path, _)| path.file_name())
        .map(|name| name.to_string_lossy())
        .collect::<Vec<_>>();
    if existing.is_empty() {
        return Ok(());
    }
    let names = existing.join(", ");
    if force {
        output.log(&format!(
            "⚠️ Vorhandene Zieldatei(en) werden überschrieben (--force): {names}"
        ));
        return Ok(());
    }
    if !output.prompt_visible() {
        return Err(format!(
            "❌ Zieldatei(en) existieren bereits: {names}. Zum Überschreiben --force verwenden."
        )
        .into());
    }
    output.log(&format!(
        "⚠️ Diese Zieldatei(en) existieren bereits: {names}"
    ));
    output.prompt("Möchten Sie die Dateien überschreiben? (j/N): ");
    let (sender, receiver) = mpsc::sync_channel(1);
    // read_line kann auf dem Windows-Konsolenhandle blockieren. Der
    // Hauptthread nimmt den Abbruch auch ohne abschließende Eingabe an.
    std::thread::spawn(move || {
        let mut answer = String::new();
        let reply = io::stdin().read_line(&mut answer).map(|_| answer);
        let _ = sender.send(reply);
    });
    let accepted = loop {
        check_cancel()?;
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(answer)) => {
                let answer = answer.trim_end_matches(['\r', '\n']);
                break answer.eq_ignore_ascii_case("j") || answer.eq_ignore_ascii_case("y");
            }
            Err(RecvTimeoutError::Timeout) => continue,
            _ => break false,
        }
    };
    if accepted {
        output.log("Datei wird überschrieben...");
        Ok(())
    } else {
        Err(Failure {
            code: 2,
            message: "Vorgang abgebrochen.".into(),
        })
    }
}

fn terminal_cover(bytes: &[u8]) -> Option<String> {
    let image = hbk_import::decode_cover(bytes).ok()?;
    let width = 40;
    let height = ((u64::from(width) * u64::from(image.height())) / (2 * u64::from(image.width())))
        .clamp(1, 200) as u32;
    let image = image.thumbnail_exact(width, height).into_luma8();
    let shades = b"@%#*+=-:. ";
    let mut text = String::new();
    for row in image.rows() {
        text.extend(row.map(|pixel| shades[(usize::from(pixel[0]) * 9) / 255] as char));
        text.push('\n');
    }
    Some(text)
}
