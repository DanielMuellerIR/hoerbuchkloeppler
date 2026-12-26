use hbk_book::Book;
use std::path::Path;

pub fn command(
    exe: &Path,
    book: &Book,
    folder: &Path,
    cover_path: Option<&Path>,
) -> Result<String, String> {
    let exe = path_text(exe)?;
    let settings = &book.settings;
    let metadata = &book.metadata;
    let mut args = vec![
        path_text(folder)?.to_owned(),
        option(
            "mode",
            if settings.use_parallel_encoding {
                "parallel"
            } else {
                "standard"
            },
        ),
        option("bitrate", &settings.bitrate),
        option("samplerate", settings.sample_rate),
        if settings.is_mono {
            "--mono"
        } else {
            "--stereo"
        }
        .to_owned(),
    ];
    if settings.import_worker_limit != 4 {
        args.push(option("import-workers", settings.import_worker_limit));
    }
    if let Some(workers) = settings.worker_limit {
        args.push(option("workers", workers));
    }
    if let Some(hours) = settings.max_duration_hours {
        args.push(option("max-duration", hours));
    }
    for (name, value) in [
        ("title", &metadata.title),
        ("author", &metadata.author),
        ("genre", &metadata.genre),
        ("narrator", &metadata.narrator),
        ("series", &metadata.series),
        ("volume-number", &metadata.volume_number),
        ("language", &metadata.language),
    ] {
        // Auch --title= ohne Wert ist im Windows-Parser ein absichtlicher
        // Override und verhindert, dass entfernte Tags zurückkehren.
        args.push(option(name, value));
    }
    for (enabled, flag) in [
        (settings.analyze_loudness, "--analyze-loudness"),
        (settings.normalize_loudness, "--normalize-loudness"),
        (settings.is_verbose, "--verbose"),
    ] {
        if enabled {
            args.push(flag.to_owned());
        }
    }
    if book.cover_suppressed {
        args.push("--no-cover".into());
    } else if let Some(cover) = cover_path {
        args.push(option("cover", path_text(cover)?));
    }
    if exe.contains('\0') || args.iter().any(|arg| arg.contains('\0')) {
        return Err("Ein Argument enthält ein unzulässiges Nullzeichen.".into());
    }
    #[cfg(target_os = "linux")]
    {
        return shell_command(exe, &args);
    }
    #[cfg(not(target_os = "linux"))]
    windows_command(exe, &args)
}

#[cfg(any(test, target_os = "linux"))]
fn shell_command(exe: &str, args: &[String]) -> Result<String, String> {
    let words = std::iter::once(exe).chain(args.iter().map(String::as_str));
    words
        .map(|word| {
            if word.chars().any(char::is_control) {
                return Err("Der Terminalbefehl darf keine Steuerzeichen enthalten.".to_string());
            }
            Ok(format!("'{}'", word.replace('\'', "'\\''")))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|words| words.join(" "))
}

#[cfg(not(target_os = "linux"))]
fn windows_command(exe: &str, args: &[String]) -> Result<String, String> {
    let native = args
        .iter()
        .map(|arg| windows_argument(arg))
        .collect::<Vec<_>>()
        .join(" ");
    if exe.encode_utf16().count() + native.encode_utf16().count() + 4 >= 32_767 {
        return Err("Der CLI-Befehl überschreitet die Windows-Grenze für die Befehlszeile.".into());
    }
    // ProcessStartInfo.Arguments ist bereits die native Befehlszeile.
    // Ein PowerShell-Aufruf mit & und einzelnen nativen Argumenten würde
    // dafür unter 5.1 und 7 unterschiedliche Anführungszeichen verarbeiten.
    Ok(format!(
        "& {{ $hbk = New-Object System.Diagnostics.ProcessStartInfo; $hbk.FileName = {}; $hbk.Arguments = {}; $hbk.UseShellExecute = $false; $p = [System.Diagnostics.Process]::Start($hbk); $p.WaitForExit(); $global:LASTEXITCODE = $p.ExitCode; $p.Dispose() }}",
        powershell_literal(exe), powershell_literal(&native)
    ))
}

fn path_text(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("Pfad enthält ungültiges Unicode: {}", path.display()))
}

fn option(name: &str, value: impl std::fmt::Display) -> String {
    format!("--{name}={value}")
}

#[cfg(any(test, not(target_os = "linux")))]
fn windows_argument(value: &str) -> String {
    // Die C-Laufzeit liest einfache Backslashes wörtlich. Direkt vor einem
    // Anführungszeichen muss jeder wörtliche Backslash verdoppelt werden.
    let mut result = String::from("\"");
    let mut slashes = 0;
    for ch in value.chars() {
        if ch == '\\' {
            slashes += 1;
            continue;
        }
        let count = if ch == '"' { slashes * 2 + 1 } else { slashes };
        result.extend(std::iter::repeat_n('\\', count));
        result.push(ch);
        slashes = 0;
    }
    result.extend(std::iter::repeat_n('\\', slashes * 2));
    result.push('"');
    result
}

#[cfg(any(test, not(target_os = "linux")))]
fn powershell_literal(value: &str) -> String {
    let mut result = String::from("('");
    for ch in value.chars() {
        if ch == '\'' {
            result.push_str("''");
        } else if ch.is_control() || matches!(ch, '\u{2018}'..='\u{201b}' | '\u{2028}' | '\u{2029}')
        {
            // Der Inhalt bleibt eine einzige Clipboard-Zeile. PowerShell
            // behandelt typografische Apostrophe sonst als Stringbegrenzer.
            result.push_str(&format!("' + [char]0x{:04X} + '", u32::from(ch)));
        } else {
            result.push(ch);
        }
    }
    result.push_str("')");
    result
}

pub fn copy_text(text: String) -> Result<(), String> {
    // Unter X11 muss der Eigentümer der Zwischenablage weiterleben.
    static CLIPBOARD: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);
    let mut slot = CLIPBOARD
        .lock()
        .map_err(|_| "Zwischenablage ist gesperrt.")?;
    if slot.is_none() {
        *slot = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
    }
    slot.as_mut()
        .unwrap()
        .set_text(text)
        .map_err(|e| e.to_string())
}

#[cfg(any(windows, target_os = "linux"))]
pub fn open(book: &Book, folder: &Path, cover_path: Option<&Path>) -> Result<(), String> {
    use std::process::Command;

    if !book.cover_suppressed {
        if let Some(cover) = cover_path {
            let bytes = hbk_import::cover(cover)?;
            if book.cover.as_deref() != Some(bytes.as_slice()) {
                return Err("Die gewählte Coverdatei wurde seit dem Import verändert.".into());
            }
        }
    }
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let directory = exe.parent().ok_or("Der Programmordner fehlt.")?;
    let cli = directory.join(if cfg!(windows) {
        "kloeppler.exe"
    } else {
        "kloeppler"
    });
    if !cli.is_file() {
        return Err("Das Programm „kloeppler“ wurde nicht gefunden.".into());
    }
    let invocation = command(&cli, book, folder, cover_path)?;
    #[cfg(target_os = "linux")]
    {
        copy_text(invocation)?;
        let mut child = Command::new("/usr/bin/x-terminal-emulator")
            .current_dir(directory)
            .spawn()
            .map_err(|error| {
                format!(
                    "Der Befehl wurde kopiert. Das Terminal konnte nicht gestartet werden: {error}"
                )
            })?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
    #[cfg(windows)]
    {
        use std::path::PathBuf;
        let local_app_data = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA fehlt.")?;
        let terminal = PathBuf::from(local_app_data).join(r"Microsoft\WindowsApps\wt.exe");
        let system_root = std::env::var_os("SystemRoot").ok_or("SystemRoot fehlt.")?;
        let powershell =
            PathBuf::from(system_root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        if !powershell.is_file() {
            return Err("Windows PowerShell wurde nicht gefunden.".into());
        }
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|error| format!("Zwischenablage konnte nicht geöffnet werden: {error}"))?;
        clipboard
            .set_text(invocation)
            .map_err(|error| format!("CLI-Befehl konnte nicht kopiert werden: {error}"))?;

        // Weder Zwischenablage noch Benutzereingaben an Windows Terminal
        // weiterreichen. Das neue Fenster öffnet einen leeren PowerShell-Tab.
        Command::new(terminal)
            .current_dir(directory)
            .args(["-w", "new", "new-tab", "--startingDirectory", "."])
            .arg(powershell)
            .args(["-NoLogo", "-NoProfile"])
            .spawn()
            .map_err(|error| {
                format!(
                "Der Befehl wurde kopiert. Windows Terminal konnte nicht gestartet werden: {error}"
            )
            })?;
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn open(_book: &Book, _folder: &Path, _cover_path: Option<&Path>) -> Result<(), String> {
    Err("Windows Terminal ist nur unter Windows verfügbar.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbk_book::{Metadata, Settings};

    #[test]
    fn native_quotes_preserve_windows_paths_and_embedded_quotes() {
        assert_eq!(windows_argument(""), r#""""#);
        assert_eq!(windows_argument(r#"C:\Ordner\"#), r#""C:\Ordner\\""#);
        assert_eq!(windows_argument(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn powershell_literal_is_a_single_line_and_has_no_expansions() {
        assert_eq!(
            powershell_literal("O'Neil $(Test)“ ’\nZ"),
            "('O''Neil $(Test)“ ' + [char]0x2019 + '' + [char]0x000A + 'Z')"
        );
    }

    #[test]
    fn shell_quotes_and_rejects_control_codes() {
        assert_eq!(
            shell_command("kloeppler", &["O'Neil $(x)".into()]).unwrap(),
            r"'kloeppler' 'O'\''Neil $(x)'"
        );
        assert!(shell_command("cli", &["abc\nxyz".into()]).is_err());
    }

    #[test]
    fn handoff_retains_defaults_empty_metadata_and_cover_precedence() {
        let book = Book {
            chapters: Vec::new(),
            metadata: Metadata {
                title: "-Buch".into(),
                ..Metadata::default()
            },
            settings: Settings {
                max_duration_hours: Some(2),
                is_verbose: true,
                ..Settings::default()
            },
            cover: None,
            cover_suppressed: true,
        };
        let text = command(
            Path::new(r"C:\Programme\HBK\kloeppler.exe"),
            &book,
            Path::new(r"C:\Hörbücher\Stimme"),
            Some(Path::new(r"C:\Bild.png")),
        )
        .unwrap();
        #[cfg(target_os = "linux")]
        assert!(text.contains("'--title=-Buch' '--author='"));
        #[cfg(not(target_os = "linux"))]
        {
            assert!(text.contains(r#""--title=-Buch" "--author=""#));
            assert!(text.contains(r#""--max-duration=2""#));
            assert!(text.contains(r#""--verbose" "--no-cover""#));
        }
        assert!(!text.contains("--cover="));
    }
}
