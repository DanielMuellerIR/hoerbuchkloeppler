use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub const HELP: &str = include_str!("help.txt");

pub enum Command {
    Help,
    Run(Box<Options>),
}

pub enum Input {
    Folder(PathBuf),
    Project(PathBuf),
    Files(Vec<PathBuf>),
}

impl Input {
    pub fn first(&self) -> &PathBuf {
        match self {
            Self::Folder(path) | Self::Project(path) => path,
            Self::Files(paths) => &paths[0],
        }
    }
}

pub struct Options {
    pub input: Input,
    pub inspect: bool,
    pub json: bool,
    pub parallel: Option<bool>,
    pub bitrate: Option<String>,
    pub sample_rate: Option<u32>,
    pub max_duration: Option<u64>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub genre: Option<String>,
    pub cover: Option<PathBuf>,
    pub no_cover: bool,
    pub mono: Option<bool>,
    pub output: Option<PathBuf>,
    pub verbose: bool,
    pub force: bool,
    pub workers: Option<usize>,
    pub import_workers: Option<usize>,
    pub analyze_loudness: bool,
    pub normalize_loudness: bool,
    pub narrator: Option<String>,
    pub series: Option<String>,
    pub volume_number: Option<String>,
    pub language: Option<String>,
}

const FLAGS: &[&str] = &[
    "inspect",
    "no-cover",
    "mono",
    "stereo",
    "verbose",
    "force",
    "analyze-loudness",
    "normalize-loudness",
    "help",
];
const VALUES: &[&str] = &[
    "project",
    "file",
    "format",
    "mode",
    "bitrate",
    "samplerate",
    "max-duration",
    "title",
    "author",
    "genre",
    "cover",
    "output",
    "workers",
    "import-workers",
    "narrator",
    "series",
    "volume-number",
    "language",
];

fn short_name(short: char) -> Option<&'static str> {
    match short {
        'm' => Some("mode"),
        'o' => Some("output"),
        'v' => Some("verbose"),
        'f' => Some("force"),
        'h' => Some("help"),
        _ => None,
    }
}

pub fn parse(arguments: Vec<String>) -> Result<Command, String> {
    let mut args = arguments.into_iter().peekable();
    let mut flags = HashSet::new();
    let mut values = HashMap::new();
    let mut folder = None;
    let mut files = Vec::new();
    let mut positional = false;
    let mut unexpected = None;
    while let Some(arg) = args.next() {
        if !positional && arg == "--" {
            positional = true;
            continue;
        }
        let (name, inline) = if let Some(long) = arg.strip_prefix("--").filter(|_| !positional) {
            let (name, inline) = long
                .split_once('=')
                .map_or((long, None), |(n, v)| (n, Some(v)));
            let Some(name) = FLAGS
                .iter()
                .chain(VALUES)
                .copied()
                .find(|&known| known == name)
            else {
                unexpected.get_or_insert_with(|| format!("Unbekannte Option '{arg}'."));
                continue;
            };
            (name, inline)
        } else if arg.starts_with('-') && arg != "-" && !positional {
            let short = &arg[1..];
            let (key, inline) = short
                .split_once('=')
                .map_or((short, None), |(n, v)| (n, Some(v)));
            let mut letters = key.char_indices();
            let Some((last, suffix)) = letters.next_back() else {
                unexpected.get_or_insert_with(|| format!("Unbekannte Option '{arg}'."));
                continue;
            };
            if last > 0 && inline.is_some() {
                unexpected.get_or_insert_with(|| format!("Unbekannte Option '{arg}'."));
                continue;
            }
            for (_, flag) in letters {
                match short_name(flag) {
                    Some(name) if FLAGS.contains(&name) => {
                        flags.insert(name);
                    }
                    _ => {
                        unexpected.get_or_insert_with(|| format!("Unbekannte Option '{arg}'."));
                    }
                }
            }
            let Some(name) = short_name(suffix) else {
                unexpected.get_or_insert_with(|| format!("Unbekannte Option '{arg}'."));
                continue;
            };
            (name, inline)
        } else {
            if folder.replace(PathBuf::from(&arg)).is_some() {
                unexpected.get_or_insert_with(|| format!("Unerwartetes Argument '{arg}'."));
            }
            continue;
        };

        if FLAGS.contains(&name) {
            if inline.is_some() && name != "help" {
                return Err(format!("--{name} erwartet keinen Wert."));
            }
            flags.insert(name);
            continue;
        }
        let value = match inline {
            Some(value) => value.to_owned(),
            None => args
                .next_if(|next| !next.starts_with('-') || next == "-")
                .ok_or_else(|| format!("Für --{name} fehlt ein Wert."))?,
        };
        if name == "file" {
            files.push(PathBuf::from(value));
        } else {
            values.insert(name, value);
        }
    }

    if flags.contains("help") {
        return Ok(Command::Help);
    }
    if let Some(error) = unexpected {
        return Err(error);
    }
    let import_workers = number(values.remove("import-workers"), "import-workers", 1, 8)?;
    let language = values.remove("language");
    if let Some(value) = &language {
        hbk_book::output_language(value)?;
    }
    let volume_number = values.remove("volume-number");
    if let Some(value) = &volume_number {
        if !value.is_empty()
            && (value.starts_with('0')
                || !value.bytes().all(|c| c.is_ascii_digit())
                || value.parse::<u16>().is_err())
        {
            return Err("Bandnummer muss leer oder eine Zahl von 1 bis 65535 sein.".into());
        }
    }
    let json = match values.remove("format").as_deref().unwrap_or("text") {
        "text" => false,
        "json" => true,
        _ => return Err("--format erwartet text oder json.".into()),
    };
    let input = match (folder, values.remove("project"), files.is_empty()) {
        (Some(path), None, true) => Input::Folder(path),
        (None, Some(path), true) => Input::Project(path.into()),
        (None, None, false) => Input::Files(files),
        _ => {
            return Err("Genau einen Ordner, --project oder eine Folge von --file angeben.".into())
        }
    };
    let workers = number(values.remove("workers"), "workers", 1, 32)?;
    let parallel = match values.remove("mode") {
        None => None,
        Some(value) if value.eq_ignore_ascii_case("parallel") => Some(true),
        Some(value) if value.eq_ignore_ascii_case("standard") => Some(false),
        Some(value) => {
            return Err(format!(
                "Ungültiger --mode '{value}'. Erlaubt: 'parallel' oder 'standard'."
            ))
        }
    };
    let bitrate = values.remove("bitrate");
    if let Some(value) = &bitrate {
        let settings = hbk_book::Settings {
            bitrate: value.clone(),
            ..Default::default()
        };
        if !settings
            .bits_per_second()
            .is_some_and(|bps| (8_000..=320_000).contains(&bps))
        {
            return Err(format!("Ungültige --bitrate '{value}'. Erwartet werden 8 bis 320 kbit/s, z.B. '48k' oder '64000'."));
        }
    }
    let sample_rate = number(values.remove("samplerate"), "samplerate", 8000, 48000)?;
    if sample_rate.is_some_and(|rate| !hbk_book::AAC_RATES.contains(&(rate as u32))) {
        return Err(format!(
            "Für AAC sind folgende Abtastraten in Hz möglich: {:?}",
            hbk_book::AAC_RATES
        ));
    }
    let max_duration = number(values.remove("max-duration"), "max-duration", 0, i64::MAX)?;
    let mono = match (flags.contains("mono"), flags.contains("stereo")) {
        (true, true) => return Err("--mono und --stereo schließen sich gegenseitig aus.".into()),
        (true, false) => Some(true),
        (false, true) => Some(false),
        (false, false) => None,
    };
    let cover = values.remove("cover").map(PathBuf::from);
    let no_cover = flags.contains("no-cover");
    if cover.is_some() && no_cover {
        return Err("--cover und --no-cover schließen sich gegenseitig aus.".into());
    }
    Ok(Command::Run(Box::new(Options {
        input,
        json,
        inspect: flags.contains("inspect"),
        parallel,
        bitrate,
        sample_rate: sample_rate.map(|value| value as u32),
        max_duration: max_duration.map(|value| value as u64),
        mono,
        cover,
        no_cover,
        verbose: flags.contains("verbose"),
        force: flags.contains("force"),
        output: values.remove("output").map(PathBuf::from),
        workers: workers.map(|value| value as usize),
        import_workers: import_workers.map(|value| value as usize),
        analyze_loudness: flags.contains("analyze-loudness"),
        normalize_loudness: flags.contains("normalize-loudness"),
        title: values.remove("title"),
        author: values.remove("author"),
        genre: values.remove("genre"),
        narrator: values.remove("narrator"),
        series: values.remove("series"),
        volume_number,
        language,
    })))
}

fn number(value: Option<String>, name: &str, low: i64, high: i64) -> Result<Option<i64>, String> {
    value
        .map(|value| {
            value
                .parse::<i64>()
                .ok()
                .filter(|n| (low..=high).contains(n))
                .ok_or_else(|| {
                    format!("Ungültiger Wert '{value}' für --{name}. Erwartet: {low}–{high}.")
                })
        })
        .transpose()
}
