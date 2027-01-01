//! clipforge core library.
//!
//! Everything media-related is delegated to the user's own `ffmpeg` /
//! `ffprobe` binaries, run as separate processes. clipforge never bundles,
//! links, or downloads FFmpeg — see the README for the licence rationale.

pub mod convert;
pub mod ffmpeg;
pub mod preset;
pub mod probe;
pub mod progress;
pub mod queue;

use std::fmt;
use std::path::PathBuf;

/// Errors surfaced to the CLI and GUI. Messages are written for end users,
/// not for developers: each one says what happened and, where possible,
/// what to do next.
#[derive(Debug)]
pub enum Error {
    /// ffmpeg/ffprobe could not be found on this system.
    FfmpegMissing { tool: &'static str },
    /// The input file does not exist or is not readable.
    InputMissing(PathBuf),
    /// ffprobe ran but could not understand the file.
    ProbeFailed { path: PathBuf, detail: String },
    /// The chosen preset cannot be applied to this input
    /// (e.g. burn-in subtitles when the file has none).
    PresetNotApplicable(String),
    /// ffmpeg exited non-zero; `detail` is the tail of its stderr.
    ConvertFailed { detail: String },
    /// The user cancelled the conversion.
    Cancelled,
    /// Plain I/O failure.
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::FfmpegMissing { tool } => write!(
                f,
                "{tool} was not found on this system.\n{}",
                ffmpeg::install_guidance()
            ),
            Error::InputMissing(p) => write!(f, "input file not found: {}", p.display()),
            Error::ProbeFailed { path, detail } => write!(
                f,
                "could not read media info from {} — is it a valid video/audio file? ({detail})",
                path.display()
            ),
            Error::PresetNotApplicable(msg) => write!(f, "{msg}"),
            Error::ConvertFailed { detail } => {
                write!(f, "ffmpeg failed to convert this file:\n{detail}")
            }
            Error::Cancelled => write!(f, "cancelled"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Human-readable byte size, e.g. `24.6 MB`.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1000.0 && unit < UNITS.len() - 1 {
        size /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

/// Human-readable duration, e.g. `1:23` or `1:02:03`.
pub fn human_duration(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "?:??".to_string();
    }
    let total = secs.round() as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_size_formats() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(24_600_000), "24.6 MB");
        assert_eq!(human_size(1_500_000_000), "1.5 GB");
    }

    #[test]
    fn human_duration_formats() {
        assert_eq!(human_duration(83.0), "1:23");
        assert_eq!(human_duration(3723.0), "1:02:03");
        assert_eq!(human_duration(f64::NAN), "?:??");
    }
}
