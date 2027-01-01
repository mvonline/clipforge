//! Running one conversion: spawn ffmpeg, stream progress, support cancel.

use crate::preset::Preset;
use crate::probe::{probe, MediaInfo};
use crate::progress::ProgressParser;
use crate::{ffmpeg, Error, Result};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Pick an output path that does not exist yet:
/// `clip-small-for-sharing.mp4`, then `...-1.mp4`, `...-2.mp4`, …
/// clipforge never silently overwrites an existing file.
pub fn unique_output_path(input: &Path, preset: Preset, out_dir: &Path) -> PathBuf {
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".to_string());
    let ext = preset.output_extension();
    let first = out_dir.join(format!("{stem}-{}.{ext}", preset.id()));
    if !first.exists() {
        return first;
    }
    for n in 1..10_000 {
        let candidate = out_dir.join(format!("{stem}-{}-{n}.{ext}", preset.id()));
        if !candidate.exists() {
            return candidate;
        }
    }
    // Practically unreachable; timestamp suffix as a last resort.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    out_dir.join(format!("{stem}-{}-{stamp}.{ext}", preset.id()))
}

/// Convert one file. `on_progress` receives fractions in `0.0..=1.0`.
/// Setting `cancel` kills ffmpeg and removes the partial output.
pub fn convert(
    input: &Path,
    preset: Preset,
    out_dir: &Path,
    cancel: &Arc<AtomicBool>,
    on_progress: &mut dyn FnMut(f32),
) -> Result<PathBuf> {
    let info = probe(input)?;
    convert_with_info(&info, preset, out_dir, cancel, on_progress)
}

/// Like [`convert`], but reuses an already-probed [`MediaInfo`].
pub fn convert_with_info(
    info: &MediaInfo,
    preset: Preset,
    out_dir: &Path,
    cancel: &Arc<AtomicBool>,
    on_progress: &mut dyn FnMut(f32),
) -> Result<PathBuf> {
    std::fs::create_dir_all(out_dir)?;
    let output = unique_output_path(&info.path, preset, out_dir);
    // Build args before spawning so preset errors (e.g. no subtitles)
    // fail fast without leaving a partial file behind.
    let mut args = preset.ffmpeg_args(&info.path, &output, info)?;
    // Progress plumbing goes before the output path (last arg).
    let output_arg = args.pop().expect("args end with output path");
    args.extend([
        "-progress".to_string(),
        "pipe:1".to_string(),
        "-nostats".to_string(),
        output_arg,
    ]);

    let mut child = Command::new(ffmpeg::ffmpeg_path())
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::FfmpegMissing { tool: "ffmpeg" }
            } else {
                Error::Io(e)
            }
        })?;

    // Drain stderr on a thread so a chatty ffmpeg cannot deadlock us;
    // keep only the tail for error reporting.
    let stderr_tail = Arc::new(std::sync::Mutex::new(String::new()));
    let stderr_thread = child.stderr.take().map(|mut err| {
        let tail = Arc::clone(&stderr_tail);
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = err.read_to_string(&mut buf);
            let lines: Vec<&str> = buf.lines().collect();
            let start = lines.len().saturating_sub(12);
            if let Ok(mut t) = tail.lock() {
                *t = lines[start..].join("\n");
            }
        })
    });

    let total = preset.effective_duration(info);
    let mut parser = ProgressParser::new();
    let mut cancelled = false;
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                let _ = child.kill();
                break;
            }
            match line {
                Ok(line) => {
                    if let Some(prog) = parser.feed_line(&line) {
                        on_progress(prog.fraction(total));
                    }
                }
                Err(_) => break,
            }
        }
    }
    // If stdout closed but the child lingers and cancel arrives late,
    // still honour it.
    loop {
        match child.try_wait()? {
            Some(status) => {
                if let Some(t) = stderr_thread {
                    let _ = t.join();
                }
                if cancelled || cancel.load(Ordering::Relaxed) {
                    let _ = std::fs::remove_file(&output);
                    return Err(Error::Cancelled);
                }
                if status.success() && output.is_file() {
                    on_progress(1.0);
                    return Ok(output);
                }
                let _ = std::fs::remove_file(&output);
                let detail = stderr_tail
                    .lock()
                    .map(|t| t.clone())
                    .unwrap_or_default();
                return Err(Error::ConvertFailed {
                    detail: if detail.is_empty() {
                        format!("ffmpeg exited with {status}")
                    } else {
                        detail
                    },
                });
            }
            None => {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    let _ = child.kill();
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_output_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("clipforge-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = Path::new("/videos/holiday.mp4");
        let first = unique_output_path(input, Preset::SmallForSharing, &dir);
        assert_eq!(
            first.file_name().unwrap().to_string_lossy(),
            "holiday-small-for-sharing.mp4"
        );
        std::fs::write(&first, b"x").unwrap();
        let second = unique_output_path(input, Preset::SmallForSharing, &dir);
        assert_eq!(
            second.file_name().unwrap().to_string_lossy(),
            "holiday-small-for-sharing-1.mp4"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
