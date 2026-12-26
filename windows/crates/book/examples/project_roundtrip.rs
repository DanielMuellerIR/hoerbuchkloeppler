use hbk_book::Book;
use serde_json::Value;
use std::{path::Path, sync::atomic::AtomicBool};

fn check_relative(path: &Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let data: Value = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let sources = data["sources"]
        .as_array()
        .ok_or("Das Projekt hat keine Quellenliste.")?;
    if sources.len() != 2
        || !sources.iter().all(|source| {
            ["location", "readLocation"]
                .iter()
                .all(|key| source[key]["isRelative"] == true)
        })
    {
        return Err("Es werden zwei ausschließlich relative Quellbindungen erwartet.".into());
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let input = args
        .next()
        .ok_or("Aufruf: project_roundtrip <vom-mac.hkproject>")?;
    if args.next().is_some() {
        return Err("Aufruf: project_roundtrip <vom-mac.hkproject>".into());
    }
    let input = Path::new(&input);
    let output = input.with_file_name("aus-windows.hkproject");
    if std::fs::symlink_metadata(&output).is_ok() {
        return Err(format!(
            "Die Prüfdatei existiert bereits: {}",
            output.display()
        ));
    }
    let book = Book::load(input)?;
    check_relative(input)?;
    let cancel = AtomicBool::new(false);
    let issues = book.issues(&cancel)?;
    if !issues.is_empty() || book.chapters.len() != 3 {
        return Err(format!(
            "Drei Kapitel ohne Quellprobleme erwartet, gefunden: {}, {issues:?}",
            book.chapters.len()
        ));
    }
    book.save(&output)?;
    let reloaded = Book::load(&output)?;
    check_relative(&output)?;
    if !reloaded.issues(&cancel)?.is_empty()
        || reloaded.chapters != book.chapters
        || reloaded.metadata != book.metadata
        || reloaded.settings != book.settings
        || reloaded.cover != book.cover
        || reloaded.cover_suppressed != book.cover_suppressed
    {
        return Err("Das geschriebene Projekt unterscheidet sich nach erneutem Laden.".into());
    }
    println!("{}", output.display());
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
