#[cfg(not(windows))]
use std::path::Path;

#[cfg(any(windows, test))]
mod pcm;
#[cfg(windows)]
mod wasapi;

#[cfg(windows)]
pub use wasapi::Player;

/// Auf anderen Plattformen steht der native Windows-Spieler nicht zur Verfügung.
#[cfg(not(windows))]
pub struct Player;

#[cfg(not(windows))]
impl Player {
    pub fn start(_tools: &Path, _file: &Path, _start: f64, _duration: f64) -> Result<Self, String> {
        Err("Wiedergabe über WASAPI setzt Windows voraus.".into())
    }

    pub fn position(&self) -> Result<Option<f64>, String> {
        Err("Wiedergabe über WASAPI setzt Windows voraus.".into())
    }
}
