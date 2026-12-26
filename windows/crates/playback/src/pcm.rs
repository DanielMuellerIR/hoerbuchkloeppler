use std::path::Path;
use std::process::Command;

pub const RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
pub const SAMPLE_BYTES: u16 = 2;
pub const FRAME_BYTES: usize = (CHANNELS * SAMPLE_BYTES) as usize;

pub fn decoder(tools: &Path, file: &Path, start: f64, duration: f64) -> Result<Command, String> {
    let end = start + duration;
    if !(start.is_finite() && start >= 0.0 && duration > 0.0 && end.is_finite())
        || end >= i64::MAX as f64 / 1_000_000.0
        || duration < 1.0 / f64::from(RATE)
    {
        return Err("Ungültiger Abschnitt für die Wiedergabe.".into());
    }
    let file = std::path::absolute(file).map_err(|error| error.to_string())?;
    if !file.is_file() {
        return Err(format!(
            "Audioquelle fehlt oder ist nicht lesbar: {}",
            file.display()
        ));
    }
    let mut command = Command::new(tools.join(if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }));
    command
        .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-ss"])
        .arg(format!("{start:.9}"))
        .args(["-protocol_whitelist", "file,pipe", "-i"])
        .arg(file)
        .args(["-t"])
        .arg(format!("{duration:.9}"))
        .args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac"])
        .arg(CHANNELS.to_string())
        .arg("-ar")
        .arg(RATE.to_string())
        .args(["-c:a", "pcm_s16le", "-f", "s16le", "pipe:1"]);
    Ok(command)
}

/// Zählt nur eingereichte PCM-Frames. Nach einem Pufferleerlauf startet die
/// Geräte-Uhr bei null, die Buchposition behält aber ihren bisherigen Wert.
#[cfg(any(windows, test))]
#[derive(Default)]
pub struct Timeline {
    completed_frames: u64,
    submitted_frames: u64,
}

#[cfg(any(windows, test))]
impl Timeline {
    pub fn submit(&mut self, frames: u32) {
        self.submitted_frames += u64::from(frames);
    }

    pub fn audio_time(&self, stream_time: f64) -> f64 {
        Self::seconds(self.completed_frames) + stream_time.min(Self::seconds(self.submitted_frames))
    }

    pub fn drained(&self, stream_time: f64, padding: u32) -> bool {
        padding == 0 && stream_time >= Self::seconds(self.submitted_frames)
    }

    pub fn reset(&mut self) {
        self.completed_frames += self.submitted_frames;
        self.submitted_frames = 0;
    }

    pub fn has_frames(&self) -> bool {
        self.completed_frames != 0 || self.submitted_frames != 0
    }

    fn seconds(frames: u64) -> f64 {
        frames as f64 / f64::from(RATE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;

    #[test]
    fn device_clock_reports_only_played_audio_across_buffer_refills() {
        assert_eq!(FRAME_BYTES, 4);
        let mut timeline = Timeline::default();
        assert!(!timeline.has_frames());
        timeline.submit(4_800);
        assert!(timeline.has_frames());
        assert_eq!(timeline.audio_time(0.0), 0.0);
        assert_eq!(timeline.audio_time(0.04), 0.04);
        assert!(!timeline.drained(0.12, 4));
        assert!(!timeline.drained(0.09, 0));
        assert!(timeline.drained(0.12, 0));
        assert_eq!(timeline.audio_time(0.12), 0.1);
        timeline.reset();
        timeline.submit(9_600);
        assert_eq!(timeline.audio_time(0.0), 0.1);
        assert!((timeline.audio_time(0.05) - 0.15).abs() < 1e-12);
        assert!((timeline.audio_time(2.0) - 0.3).abs() < 1e-12);
    }

    #[test]
    fn invalid_ranges_fail_before_decoder_launch() {
        let cwd = std::env::current_dir().unwrap();
        for (start, duration) in [
            (-1.0, 1.0),
            (1.0, -1.0),
            (1.0, f64::NAN),
            (f64::INFINITY, 1.0),
            (0.0, 0.000_001),
            (1e20, 1.0),
        ] {
            assert!(decoder(&cwd, &cwd.join("Cargo.toml"), start, duration)
                .unwrap_err()
                .contains("Ungültiger Abschnitt"));
        }
    }

    #[test]
    fn decoder_reads_only_the_requested_pcm_frames() {
        // Der externe Referenztest ist optional, wenn FFmpeg nicht installiert ist.
        let Some(tools) = std::env::var_os("HBK_TEST_TOOLS") else {
            return;
        };
        let tools = Path::new(&tools);
        let ffmpeg = tools.join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        let temp = tempfile::tempdir().unwrap();
        let music = temp.path().join("Ausschnitt–🎧.wav");
        assert!(Command::new(ffmpeg)
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=1",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&music)
            .stdin(Stdio::null())
            .status()
            .unwrap()
            .success());

        let complete = decoder(tools, &music, 0.0, 1.0).unwrap().output().unwrap();
        let selected = decoder(tools, &music, 0.2, 0.1).unwrap().output().unwrap();
        assert!(complete.status.success());
        assert!(selected.status.success());
        assert_eq!(complete.stdout.len(), 48_000 * FRAME_BYTES);
        assert_eq!(
            selected.stdout,
            complete.stdout[9_600 * FRAME_BYTES..14_400 * FRAME_BYTES]
        );
    }
}
