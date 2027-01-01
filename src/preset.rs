//! Destination presets: "where is this video going?" instead of codec knobs.
//!
//! Each preset knows how to build its ffmpeg argument list and how to
//! estimate an output-size *range*. Estimates are honest ranges, never a
//! fake-exact number: content complexity moves the real result.

use crate::probe::MediaInfo;
use crate::{Error, Result};
use std::path::Path;
use std::str::FromStr;

/// Target cap for the sharing preset: 25 MB fits most chat/email limits.
pub const SHARING_CAP_BYTES: u64 = 25_000_000;
/// GIFs are capped at this many seconds from the start of the clip.
pub const GIF_MAX_SECS: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    SmallForSharing,
    HighQuality,
    AudioOnlyMp3,
    ShortGif,
    Vertical916,
    BurnSubtitles,
}

impl Preset {
    pub fn all() -> [Preset; 6] {
        [
            Preset::SmallForSharing,
            Preset::HighQuality,
            Preset::AudioOnlyMp3,
            Preset::ShortGif,
            Preset::Vertical916,
            Preset::BurnSubtitles,
        ]
    }

    /// Stable machine-readable id (CLI `--preset`, output file names).
    pub fn id(&self) -> &'static str {
        match self {
            Preset::SmallForSharing => "small-for-sharing",
            Preset::HighQuality => "high-quality",
            Preset::AudioOnlyMp3 => "audio-only-mp3",
            Preset::ShortGif => "short-gif",
            Preset::Vertical916 => "vertical-9-16",
            Preset::BurnSubtitles => "burn-subtitles",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Preset::SmallForSharing => "Small for sharing",
            Preset::HighQuality => "High quality",
            Preset::AudioOnlyMp3 => "Audio only (MP3)",
            Preset::ShortGif => "Short GIF",
            Preset::Vertical916 => "Vertical 9:16",
            Preset::BurnSubtitles => "Burn in subtitles",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            Preset::SmallForSharing => {
                "Shrink to at most ~25 MB for chat apps and email. Max 1280px wide."
            }
            Preset::HighQuality => {
                "Keep full resolution, near-lossless H.264 (CRF 18). For archiving."
            }
            Preset::AudioOnlyMp3 => "Extract the soundtrack as a 192 kbps MP3.",
            Preset::ShortGif => "First 10 seconds as a 480px-wide GIF with a proper palette.",
            Preset::Vertical916 => "Centre-crop to 9:16 for Reels / Shorts / TikTok.",
            Preset::BurnSubtitles => {
                "Render the file's embedded subtitles into the picture itself."
            }
        }
    }

    pub fn output_extension(&self) -> &'static str {
        match self {
            Preset::AudioOnlyMp3 => "mp3",
            Preset::ShortGif => "gif",
            _ => "mp4",
        }
    }

    /// How much of the input timeline this preset consumes; used as the
    /// denominator for progress reporting.
    pub fn effective_duration(&self, info: &MediaInfo) -> f64 {
        match self {
            Preset::ShortGif => info.duration_secs.min(GIF_MAX_SECS),
            _ => info.duration_secs,
        }
    }

    /// Video/audio bitrates (bits/sec) for the sharing cap, derived from
    /// duration so the result lands under [`SHARING_CAP_BYTES`].
    /// Returns `None` when the duration is unknown.
    pub fn sharing_bitrates(&self, info: &MediaInfo) -> Option<(u64, u64)> {
        if info.duration_secs <= 0.0 {
            return None;
        }
        // 8% headroom for container overhead and rate-control overshoot.
        let cap_bps = (SHARING_CAP_BYTES as f64 * 8.0 * 0.92 / info.duration_secs) as u64;
        // Never inflate a source that is already smaller than the cap:
        // re-encoding a 400 KB clip at 8 Mb/s would make it *bigger*.
        let source_bps = (info.size_bytes as f64 * 8.0 / info.duration_secs) as u64;
        let total_bps = if source_bps > 0 {
            cap_bps.min(source_bps)
        } else {
            cap_bps
        };
        let audio_bps = if info.has_audio() {
            96_000.min(total_bps / 4)
        } else {
            0
        };
        // Never starve the video completely on very long clips, and never
        // waste bits on very short ones.
        let video_bps = total_bps
            .saturating_sub(audio_bps)
            .clamp(100_000, 8_000_000);
        Some((video_bps, audio_bps))
    }

    /// Estimated output size as a `(low, high)` byte range.
    pub fn estimate_size(&self, info: &MediaInfo) -> (u64, u64) {
        let dur = info.duration_secs.max(0.0);
        match self {
            Preset::SmallForSharing => match self.sharing_bitrates(info) {
                Some((v, a)) => {
                    let bytes = ((v + a) as f64 * dur / 8.0) as u64;
                    // Short clips may come in well under the cap.
                    (bytes / 2, (bytes * 11 / 10).min(SHARING_CAP_BYTES))
                }
                None => (1_000_000, SHARING_CAP_BYTES),
            },
            Preset::HighQuality => {
                // CRF 18 typically lands between 40% and 110% of a typical
                // camera/phone source; we say so instead of pretending.
                let base = info.size_bytes.max(1);
                (base * 2 / 5, base * 11 / 10)
            }
            Preset::AudioOnlyMp3 => {
                let bytes = (192_000.0 * dur / 8.0) as u64;
                (bytes * 9 / 10, bytes * 11 / 10 + 4096)
            }
            Preset::ShortGif => {
                // 480px, 12fps GIF: roughly 0.3–1.2 MB per second.
                let secs = dur.min(GIF_MAX_SECS);
                ((secs * 300_000.0) as u64, (secs * 1_200_000.0) as u64)
            }
            Preset::Vertical916 => {
                let base = info.size_bytes.max(1);
                (base / 4, base * 3 / 5)
            }
            Preset::BurnSubtitles => {
                let base = info.size_bytes.max(1);
                (base / 3, base * 4 / 5)
            }
        }
    }

    /// Build the ffmpeg arguments (excluding the binary name and the
    /// global `-progress` plumbing added by the converter).
    pub fn ffmpeg_args(
        &self,
        input: &Path,
        output: &Path,
        info: &MediaInfo,
    ) -> Result<Vec<String>> {
        let mut args: Vec<String> = vec![
            "-hide_banner".into(),
            "-nostdin".into(),
            "-n".into(), // never overwrite; the caller picks a free name
            "-i".into(),
            input.to_string_lossy().into_owned(),
        ];
        match self {
            Preset::SmallForSharing => {
                args.extend(["-vf".into(), "scale='min(1280,iw)':-2".into()]);
                args.extend([
                    "-c:v".into(),
                    "libx264".into(),
                    "-preset".into(),
                    "medium".into(),
                ]);
                match self.sharing_bitrates(info) {
                    Some((video_bps, audio_bps)) => {
                        args.extend([
                            "-b:v".into(),
                            video_bps.to_string(),
                            "-maxrate".into(),
                            video_bps.to_string(),
                            "-bufsize".into(),
                            (video_bps * 2).to_string(),
                        ]);
                        if info.has_audio() {
                            args.extend([
                                "-c:a".into(),
                                "aac".into(),
                                "-b:a".into(),
                                audio_bps.to_string(),
                            ]);
                        }
                    }
                    None => {
                        args.extend(["-crf".into(), "28".into()]);
                        if info.has_audio() {
                            args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "96k".into()]);
                        }
                    }
                }
                args.extend(["-movflags".into(), "+faststart".into()]);
            }
            Preset::HighQuality => {
                args.extend([
                    "-c:v".into(),
                    "libx264".into(),
                    "-preset".into(),
                    "slow".into(),
                    "-crf".into(),
                    "18".into(),
                ]);
                if info.has_audio() {
                    args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]);
                }
                args.extend(["-movflags".into(), "+faststart".into()]);
            }
            Preset::AudioOnlyMp3 => {
                if !info.has_audio() {
                    return Err(Error::PresetNotApplicable(
                        "this file has no audio track to extract".to_string(),
                    ));
                }
                args.extend([
                    "-vn".into(),
                    "-c:a".into(),
                    "libmp3lame".into(),
                    "-b:a".into(),
                    "192k".into(),
                ]);
            }
            Preset::ShortGif => {
                // Two-pass palette in a single filter graph.
                args.extend([
                    "-t".into(),
                    GIF_MAX_SECS.to_string(),
                    "-filter_complex".into(),
                    "[0:v]fps=12,scale=480:-1:flags=lanczos,split[a][b];\
                     [a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer"
                        .into(),
                    "-loop".into(),
                    "0".into(),
                ]);
            }
            Preset::Vertical916 => {
                let (w, h) = if info.height.unwrap_or(0) >= 1920 {
                    (1080, 1920)
                } else {
                    (720, 1280)
                };
                args.extend([
                    "-vf".into(),
                    format!("crop='min(iw,ih*9/16)':'min(ih,iw*16/9)',scale={w}:{h}"),
                    "-c:v".into(),
                    "libx264".into(),
                    "-preset".into(),
                    "medium".into(),
                    "-crf".into(),
                    "21".into(),
                ]);
                if info.has_audio() {
                    args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "128k".into()]);
                }
                args.extend(["-movflags".into(), "+faststart".into()]);
            }
            Preset::BurnSubtitles => {
                if !info.has_subtitles() {
                    return Err(Error::PresetNotApplicable(
                        "this file has no embedded subtitle track to burn in. \
                         clipforge does not invent subtitles — add a subtitle \
                         track to the file first, or pick another preset."
                            .to_string(),
                    ));
                }
                args.extend([
                    "-vf".into(),
                    format!("subtitles='{}'", escape_filter_path(input)),
                    "-c:v".into(),
                    "libx264".into(),
                    "-preset".into(),
                    "medium".into(),
                    "-crf".into(),
                    "20".into(),
                ]);
                if info.has_audio() {
                    args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "160k".into()]);
                }
                args.extend(["-movflags".into(), "+faststart".into()]);
            }
        }
        args.push(output.to_string_lossy().into_owned());
        Ok(args)
    }
}

impl FromStr for Preset {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Preset::all()
            .into_iter()
            .find(|p| p.id() == s)
            .ok_or_else(|| {
                format!(
                    "unknown preset '{s}'. Valid presets: {}",
                    Preset::all()
                        .iter()
                        .map(|p| p.id())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    }
}

/// Escape a path for use inside an ffmpeg filter argument
/// (`subtitles='...'`). Backslashes, colons (Windows drive letters) and
/// single quotes are the troublemakers.
fn escape_filter_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .replace(':', "\\:")
        .replace('\'', "\\'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn info(duration: f64, size: u64) -> MediaInfo {
        MediaInfo {
            path: PathBuf::from("clip.mp4"),
            duration_secs: duration,
            size_bytes: size,
            width: Some(1920),
            height: Some(1080),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            subtitle_codec: None,
            bitrate_bps: None,
        }
    }

    #[test]
    fn sharing_bitrate_respects_cap() {
        // 10-minute clip must fit in 25 MB.
        let p = Preset::SmallForSharing;
        let (v, a) = p.sharing_bitrates(&info(600.0, 400_000_000)).unwrap();
        let bytes = (v + a) as f64 * 600.0 / 8.0;
        assert!(bytes <= SHARING_CAP_BYTES as f64, "bytes={bytes}");
        assert!(v >= 100_000);
    }

    #[test]
    fn sharing_bitrate_capped_for_short_clips() {
        let p = Preset::SmallForSharing;
        let (v, _) = p.sharing_bitrates(&info(5.0, 10_000_000)).unwrap();
        assert_eq!(v, 8_000_000);
    }

    #[test]
    fn sharing_never_inflates_small_source() {
        // 400 KB over 42 s is already tiny; output must stay tiny.
        let p = Preset::SmallForSharing;
        let (v, a) = p.sharing_bitrates(&info(42.0, 400_000)).unwrap();
        assert!(v <= 200_000, "video bps {v} would inflate the file");
        let (_, hi) = p.estimate_size(&info(42.0, 400_000));
        assert!(hi < 2_000_000, "estimate hi {hi}");
        let _ = a;
    }

    #[test]
    fn estimate_ranges_are_ordered() {
        for preset in Preset::all() {
            let (lo, hi) = preset.estimate_size(&info(120.0, 100_000_000));
            assert!(lo <= hi, "{}: {lo} > {hi}", preset.id());
            assert!(hi > 0);
        }
        let (_, hi) = Preset::SmallForSharing.estimate_size(&info(600.0, 400_000_000));
        assert!(hi <= SHARING_CAP_BYTES);
    }

    #[test]
    fn preset_ids_round_trip() {
        for preset in Preset::all() {
            assert_eq!(preset.id().parse::<Preset>().unwrap(), preset);
        }
        assert!("nope".parse::<Preset>().is_err());
    }

    #[test]
    fn burn_subtitles_without_subtitles_is_honest_error() {
        let err = Preset::BurnSubtitles
            .ffmpeg_args(Path::new("a.mp4"), Path::new("b.mp4"), &info(10.0, 1000))
            .unwrap_err();
        assert!(matches!(err, Error::PresetNotApplicable(_)));
    }

    #[test]
    fn gif_args_cap_duration() {
        let args = Preset::ShortGif
            .ffmpeg_args(Path::new("a.mp4"), Path::new("b.gif"), &info(60.0, 1000))
            .unwrap();
        assert!(args.iter().any(|a| a == "10"));
        assert!(args.iter().any(|a| a.contains("palettegen")));
    }

    #[test]
    fn filter_path_escaping() {
        assert_eq!(
            escape_filter_path(Path::new(r"C:\videos\it's.mp4")),
            r"C\:/videos/it\'s.mp4"
        );
    }
}
