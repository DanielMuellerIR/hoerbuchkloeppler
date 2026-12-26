use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct Book {
    pub chapters: Vec<Chapter>,
    pub metadata: Metadata,
    pub settings: Settings,
    pub cover: Option<Vec<u8>>,
    pub cover_suppressed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    pub id: String,
    pub source_id: String,
    pub source: PathBuf,
    pub read_source: PathBuf,
    pub start: f64,
    pub duration: f64,
    pub title: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Metadata {
    #[serde(default, deserialize_with = "project::default_if_null")]
    pub title: String,
    #[serde(default, deserialize_with = "project::default_if_null")]
    pub author: String,
    #[serde(default = "default_genre", deserialize_with = "decode_genre")]
    pub genre: String,
    #[serde(default, deserialize_with = "project::default_if_null")]
    pub narrator: String,
    #[serde(default, deserialize_with = "project::default_if_null")]
    pub series: String,
    #[serde(default, deserialize_with = "project::default_if_null")]
    pub volume_number: String,
    #[serde(default, deserialize_with = "project::default_if_null")]
    pub language: String,
}

fn default_genre() -> String {
    "Hörbuch".into()
}

fn decode_genre<'de, D: serde::Deserializer<'de>>(decoder: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(decoder)?.unwrap_or_else(default_genre))
}

impl Default for Metadata {
    fn default() -> Self {
        Self {
            title: String::new(),
            author: String::new(),
            genre: default_genre(),
            narrator: String::new(),
            series: String::new(),
            volume_number: String::new(),
            language: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub is_mono: bool,
    pub bitrate: String,
    pub sample_rate: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_duration_hours: Option<u64>,
    pub use_parallel_encoding: bool,
    pub is_verbose: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_limit: Option<usize>,
    pub import_worker_limit: usize,
    pub analyze_loudness: bool,
    pub normalize_loudness: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            is_mono: true,
            bitrate: "48k".into(),
            sample_rate: 32_000,
            max_duration_hours: None,
            use_parallel_encoding: true,
            is_verbose: false,
            worker_limit: None,
            import_worker_limit: 4,
            analyze_loudness: false,
            normalize_loudness: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceIssue {
    pub id: String,
    pub path: String,
    pub reason: String,
}

mod project;

pub use project::{fingerprint, output_language};

impl<'de> Deserialize<'de> for Settings {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        use serde_json::Value;

        // Jedes Feld fällt unabhängig zurück, wie in den Mac-Einstellungen.
        let fields = serde_json::Map::<String, Value>::deserialize(decoder)?;
        fn field<T: serde::de::DeserializeOwned>(
            fields: &serde_json::Map<String, Value>,
            key: &str,
            default: T,
        ) -> T {
            fields
                .get(key)
                .and_then(|value| T::deserialize(value).ok())
                .unwrap_or(default)
        }

        let defaults = Self::default();
        Ok(Self {
            is_mono: field(&fields, "isMono", defaults.is_mono),
            bitrate: field(&fields, "bitrate", defaults.bitrate),
            sample_rate: field(&fields, "sampleRate", defaults.sample_rate),
            max_duration_hours: field(&fields, "maxDurationHours", None),
            use_parallel_encoding: field(
                &fields,
                "useParallelEncoding",
                defaults.use_parallel_encoding,
            ),
            is_verbose: field(&fields, "isVerbose", defaults.is_verbose),
            worker_limit: field(&fields, "workerLimit", None),
            import_worker_limit: field(&fields, "importWorkerLimit", defaults.import_worker_limit),
            analyze_loudness: field(&fields, "analyzeLoudness", defaults.analyze_loudness),
            normalize_loudness: field(&fields, "normalizeLoudness", defaults.normalize_loudness),
        }
        .normalized())
    }
}

/// Von FFmpegs AAC-Encoder unterstützte Abtastraten bis 48 kHz.
pub const AAC_RATES: &[u32] = &[8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000];

impl Settings {
    pub fn bits_per_second(&self) -> Option<u32> {
        let digits = self.bitrate.strip_suffix('k').unwrap_or(&self.bitrate);
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let number = digits.parse::<u32>().ok().filter(|value| *value > 0)?;
        if self.bitrate.ends_with('k') {
            number.checked_mul(1_000)
        } else {
            Some(number)
        }
    }

    pub fn normalized(&self) -> Self {
        let defaults = Self::default();
        let mut settings = self.clone();
        if !self
            .bits_per_second()
            .is_some_and(|bits| (8_000..=320_000).contains(&bits))
        {
            settings.bitrate = defaults.bitrate;
        }
        if !AAC_RATES.contains(&settings.sample_rate) {
            settings.sample_rate = defaults.sample_rate;
        }
        settings.max_duration_hours = self
            .max_duration_hours
            .filter(|hours| (1..=i64::MAX as u64).contains(hours));
        settings.worker_limit = self.worker_limit.filter(|limit| (1..=32).contains(limit));
        if !(1..=8).contains(&settings.import_worker_limit) {
            settings.import_worker_limit = defaults.import_worker_limit;
        }
        settings
    }

    pub fn effective_worker_limit(&self) -> usize {
        self.worker_limit
            .unwrap_or(4)
            .clamp(1, 32)
            .min(std::thread::available_parallelism().map_or(1, usize::from))
    }
}
