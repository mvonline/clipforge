//! Locating the user's own ffmpeg/ffprobe binaries.
//!
//! clipforge deliberately does **not** bundle FFmpeg. It runs the copy
//! already installed on the user's system as a separate process, which
//! keeps clipforge's own MIT licence clean and leaves FFmpeg's LGPL/GPL
//! obligations with the FFmpeg build the user chose to install.

use crate::{Error, Result};
use std::path::PathBuf;
use std::process::Command;

/// Path (or bare name) used to invoke ffmpeg.
/// Override with the `CLIPFORGE_FFMPEG` environment variable.
pub fn ffmpeg_path() -> PathBuf {
    std::env::var_os("CLIPFORGE_FFMPEG")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("ffmpeg"))
}

/// Path (or bare name) used to invoke ffprobe.
/// Override with the `CLIPFORGE_FFPROBE` environment variable.
pub fn ffprobe_path() -> PathBuf {
    std::env::var_os("CLIPFORGE_FFPROBE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("ffprobe"))
}

/// Version string of the installed ffmpeg, or `None` if it cannot be run.
pub fn ffmpeg_version() -> Option<String> {
    version_of(&ffmpeg_path())
}

/// Version string of the installed ffprobe, or `None` if it cannot be run.
pub fn ffprobe_version() -> Option<String> {
    version_of(&ffprobe_path())
}

fn version_of(tool: &PathBuf) -> Option<String> {
    let out = Command::new(tool).arg("-version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().map(|l| l.trim().to_string())
}

/// Fail early with install guidance if either tool is missing.
pub fn ensure_available() -> Result<()> {
    if ffmpeg_version().is_none() {
        return Err(Error::FfmpegMissing { tool: "ffmpeg" });
    }
    if ffprobe_version().is_none() {
        return Err(Error::FfmpegMissing { tool: "ffprobe" });
    }
    Ok(())
}

/// Per-OS install instructions shown when ffmpeg is missing.
/// clipforge never downloads anything silently; the user installs FFmpeg
/// themselves from their platform's normal source.
pub fn install_guidance() -> String {
    let os_specific = if cfg!(target_os = "windows") {
        "  Windows:  winget install Gyan.FFmpeg\n            (or: choco install ffmpeg, or download from https://www.gyan.dev/ffmpeg/builds/)"
    } else if cfg!(target_os = "macos") {
        "  macOS:    brew install ffmpeg\n            (or download from https://evermeet.cx/ffmpeg/)"
    } else {
        "  Linux:    sudo apt install ffmpeg        # Debian/Ubuntu\n            sudo dnf install ffmpeg        # Fedora\n            sudo pacman -S ffmpeg          # Arch"
    };
    format!(
        "clipforge uses the FFmpeg already installed on your system and does not bundle it.\n\
         Install it with:\n{os_specific}\n\
         Then restart clipforge. If ffmpeg lives somewhere unusual, point\n\
         CLIPFORGE_FFMPEG and CLIPFORGE_FFPROBE at the binaries."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guidance_mentions_no_bundling() {
        let g = install_guidance();
        assert!(g.contains("does not bundle"));
        assert!(g.contains("CLIPFORGE_FFMPEG"));
    }
}
