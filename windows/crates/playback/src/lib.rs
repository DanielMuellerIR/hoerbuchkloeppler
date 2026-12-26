#[cfg(not(any(windows, target_os = "linux")))]
use std::path::Path;

#[cfg(any(windows, target_os = "linux"))]
mod decoder;
#[cfg(any(windows, target_os = "linux", test))]
mod pcm;
#[cfg(target_os = "linux")]
mod pulse;
#[cfg(windows)]
mod wasapi;

#[cfg(target_os = "linux")]
pub use pulse::Player;
#[cfg(windows)]
pub use wasapi::Player;

/// Auf anderen Plattformen steht der native Windows-Spieler nicht zur Verfügung.
#[cfg(not(any(windows, target_os = "linux")))]
pub struct Player;

#[cfg(not(any(windows, target_os = "linux")))]
impl Player {
    pub fn start(_tools: &Path, _file: &Path, _start: f64, _duration: f64) -> Result<Self, String> {
        Err("Wiedergabe über WASAPI setzt Windows voraus.".into())
    }

    pub fn position(&self) -> Result<Option<f64>, String> {
        Err("Wiedergabe über WASAPI setzt Windows voraus.".into())
    }
}
