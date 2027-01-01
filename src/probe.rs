//! Media probing via `ffprobe -show_format -show_streams -of json`.

use crate::{ffmpeg, Error, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What clipforge needs to know about an input file.
#[derive(Debug, Clone)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub duration_secs: f64,
    pub size_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub subtitle_codec: Option<String>,
    /// Overall bitrate in bits/sec, when ffprobe reports it.
    pub bitrate_bps: Option<u64>,
}

impl MediaInfo {
    pub fn has_video(&self) -> bool {
        self.video_codec.is_some()
    }
    pub fn has_audio(&self) -> bool {
        self.audio_codec.is_some()
    }
    pub fn has_subtitles(&self) -> bool {
        self.subtitle_codec.is_some()
    }
    pub fn dimensions(&self) -> Option<String> {
        match (self.width, self.height) {
            (Some(w), Some(h)) => Some(format!("{w}×{h}")),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
struct ProbeOutput {
    format: Option<ProbeFormat>,
    streams: Option<Vec<ProbeStream>>,
}

#[derive(Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
    size: Option<String>,
    bit_rate: Option<String>,
}

#[derive(Deserialize)]
struct ProbeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    duration: Option<String>,
}

/// Probe a file with ffprobe.
pub fn probe(path: &Path) -> Result<MediaInfo> {
    if !path.is_file() {
        return Err(Error::InputMissing(path.to_path_buf()));
    }
    let output = Command::new(ffmpeg::ffprobe_path())
        .args([
            "-v",
            "error",
            "-show_format",
            "-show_streams",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::FfmpegMissing { tool: "ffprobe" }
            } else {
                Error::Io(e)
            }
        })?;
    if !output.status.success() {
        return Err(Error::ProbeFailed {
            path: path.to_path_buf(),
            detail: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    parse_probe_json(path, &output.stdout)
}

/// Parse ffprobe JSON. Split out so it can be unit-tested without ffmpeg.
pub fn parse_probe_json(path: &Path, json: &[u8]) -> Result<MediaInfo> {
    let parsed: ProbeOutput =
        serde_json::from_slice(json).map_err(|e| Error::ProbeFailed {
            path: path.to_path_buf(),
            detail: e.to_string(),
        })?;
    let streams = parsed.streams.unwrap_or_default();
    if streams.is_empty() {
        return Err(Error::ProbeFailed {
            path: path.to_path_buf(),
            detail: "no media streams found".to_string(),
        });
    }
    let mut info = MediaInfo {
        path: path.to_path_buf(),
        duration_secs: 0.0,
        size_bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        width: None,
        height: None,
        video_codec: None,
        audio_codec: None,
        subtitle_codec: None,
        bitrate_bps: None,
    };
    for s in &streams {
        match s.codec_type.as_deref() {
            Some("video") if info.video_codec.is_none() => {
                info.video_codec = s.codec_name.clone();
                info.width = s.width;
                info.height = s.height;
            }
            Some("audio") if info.audio_codec.is_none() => {
                info.audio_codec = s.codec_name.clone();
            }
            Some("subtitle") if info.subtitle_codec.is_none() => {
                info.subtitle_codec = s.codec_name.clone();
            }
            _ => {}
        }
        if info.duration_secs == 0.0 {
            if let Some(d) = s.duration.as_deref().and_then(|d| d.parse::<f64>().ok()) {
                info.duration_secs = d;
            }
        }
    }
    if let Some(fmt) = parsed.format {
        if let Some(d) = fmt.duration.as_deref().and_then(|d| d.parse::<f64>().ok()) {
            info.duration_secs = d;
        }
        if let Some(size) = fmt.size.as_deref().and_then(|s| s.parse::<u64>().ok()) {
            if size > 0 {
                info.size_bytes = size;
            }
        }
        info.bitrate_bps = fmt.bit_rate.as_deref().and_then(|b| b.parse().ok());
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &[u8] = br#"{
      "streams": [
        {"codec_name":"h264","codec_type":"video","width":1920,"height":1080,"duration":"83.5"},
        {"codec_name":"aac","codec_type":"audio"},
        {"codec_name":"mov_text","codec_type":"subtitle"}
      ],
      "format": {"duration":"83.520000","size":"52428800","bit_rate":"5020000"}
    }"#;

    #[test]
    fn parses_streams_and_format() {
        let info = parse_probe_json(Path::new("clip.mp4"), SAMPLE).unwrap();
        assert_eq!(info.width, Some(1920));
        assert_eq!(info.height, Some(1080));
        assert_eq!(info.video_codec.as_deref(), Some("h264"));
        assert_eq!(info.audio_codec.as_deref(), Some("aac"));
        assert!(info.has_subtitles());
        assert!((info.duration_secs - 83.52).abs() < 0.01);
        assert_eq!(info.size_bytes, 52_428_800);
        assert_eq!(info.dimensions().as_deref(), Some("1920×1080"));
    }

    #[test]
    fn rejects_streamless_json() {
        let err = parse_probe_json(Path::new("x.txt"), br#"{"streams":[],"format":{}}"#);
        assert!(matches!(err, Err(Error::ProbeFailed { .. })));
    }
}
