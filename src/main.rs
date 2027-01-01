//! clipforge binary: GUI by default, CLI subcommands for scripting.
//!
//! ```text
//! clipforge                                   # open the GUI
//! clipforge gui [FILES...] [--preset ID]      # GUI pre-loaded with files
//! clipforge probe FILE
//! clipforge presets
//! clipforge convert --preset small-for-sharing [--out-dir DIR] FILE...
//! ```

#[cfg(feature = "gui")]
mod gui;

use clap::{Parser, Subcommand};
use clipforge::ffmpeg;
use clipforge::preset::Preset;
use clipforge::probe::probe;
use clipforge::queue::{run_queue, Job, JobStatus};
use clipforge::{human_duration, human_size};
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "clipforge",
    version,
    about = "Drop a video, pick a destination, shrink it locally — a simple HandBrake alternative.",
    long_about = "clipforge converts video with destination presets (small for sharing, \
                  high quality, audio-only MP3, short GIF, vertical 9:16, burn-in subtitles) \
                  using the FFmpeg already installed on your system. It never bundles or \
                  downloads FFmpeg, and nothing is uploaded anywhere.\n\n\
                  Run with no arguments to open the desktop GUI."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the desktop GUI, optionally pre-loaded with files.
    Gui {
        /// Files to add to the queue on startup.
        files: Vec<PathBuf>,
        /// Preset to preselect.
        #[arg(long, default_value = "small-for-sharing")]
        preset: Preset,
        /// Output folder.
        #[arg(long)]
        out_dir: Option<PathBuf>,
    },
    /// Show duration, dimensions, codecs and size for a media file.
    Probe {
        /// File to inspect.
        file: PathBuf,
    },
    /// List the available destination presets.
    Presets,
    /// Convert one or more files with a preset (batch queue).
    Convert {
        /// Preset id (see `clipforge presets`).
        #[arg(long, default_value = "small-for-sharing")]
        preset: Preset,
        /// Output folder (default: current directory).
        #[arg(long, default_value = ".")]
        out_dir: PathBuf,
        /// Input files. A failure on one file does not stop the rest.
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        None => launch_gui(Vec::new(), Preset::SmallForSharing, None),
        Some(Command::Gui {
            files,
            preset,
            out_dir,
        }) => launch_gui(files, preset, out_dir),
        Some(Command::Probe { file }) => cmd_probe(&file),
        Some(Command::Presets) => cmd_presets(),
        Some(Command::Convert {
            preset,
            out_dir,
            files,
        }) => cmd_convert(preset, out_dir, files),
    }
}

#[cfg(feature = "gui")]
fn launch_gui(files: Vec<PathBuf>, preset: Preset, out_dir: Option<PathBuf>) -> ExitCode {
    match gui::run(files, preset, out_dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("clipforge GUI failed to start: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(feature = "gui"))]
fn launch_gui(_files: Vec<PathBuf>, _preset: Preset, _out_dir: Option<PathBuf>) -> ExitCode {
    eprintln!(
        "this clipforge build has no GUI (built without the `gui` feature).\n\
         Use `clipforge convert --help`, or rebuild with default features."
    );
    ExitCode::FAILURE
}

fn cmd_probe(file: &std::path::Path) -> ExitCode {
    if let Err(e) = ffmpeg::ensure_available() {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    match probe(file) {
        Ok(info) => {
            println!("File:      {}", info.path.display());
            println!(
                "Duration:  {} ({:.1}s)",
                human_duration(info.duration_secs),
                info.duration_secs
            );
            println!("Size:      {}", human_size(info.size_bytes));
            if let Some(dims) = info.dimensions() {
                println!("Dimensions:{dims:>12}");
            }
            if let Some(codec) = &info.video_codec {
                println!("Video:     {codec}");
            }
            if let Some(codec) = &info.audio_codec {
                println!("Audio:     {codec}");
            }
            if let Some(codec) = &info.subtitle_codec {
                println!("Subtitles: {codec} (embedded)");
            }
            if let Some(bps) = info.bitrate_bps {
                println!("Bitrate:   {:.1} Mb/s", bps as f64 / 1_000_000.0);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_presets() -> ExitCode {
    println!("Destination presets (use the id with --preset):\n");
    for preset in Preset::all() {
        println!("  {:<18} {}", preset.id(), preset.label());
        println!("  {:<18} {}\n", "", preset.description());
    }
    ExitCode::SUCCESS
}

fn cmd_convert(preset: Preset, out_dir: PathBuf, files: Vec<PathBuf>) -> ExitCode {
    if let Err(e) = ffmpeg::ensure_available() {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    let mut jobs: Vec<Job> = files
        .into_iter()
        .enumerate()
        .map(|(i, f)| Job::new(i as u64 + 1, f))
        .collect();
    for job in &jobs {
        if let Ok(info) = probe(&job.input) {
            let (lo, hi) = preset.estimate_size(&info);
            println!(
                "{} ({} · {}) -> estimated {} – {}",
                job.file_name(),
                human_duration(info.duration_secs),
                human_size(info.size_bytes),
                human_size(lo),
                human_size(hi),
            );
        }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let mut current: Option<u64> = None;
    let summary = run_queue(
        &mut jobs,
        preset,
        &out_dir,
        &cancel,
        &mut |job| match &job.status {
            JobStatus::Running { fraction } => {
                if current != Some(job.id) {
                    current = Some(job.id);
                    print!("\n{}: ", job.file_name());
                }
                print!("\r{}: {:>3.0}%", job.file_name(), fraction * 100.0);
                let _ = std::io::stdout().flush();
            }
            JobStatus::Done { output } => {
                let size = std::fs::metadata(output)
                    .map(|m| human_size(m.len()))
                    .unwrap_or_default();
                println!(
                    "\r{}: done -> {} ({size})",
                    job.file_name(),
                    output.display()
                );
            }
            JobStatus::Failed { message } => {
                eprintln!("\r{}: FAILED\n{message}", job.file_name());
            }
            JobStatus::Cancelled => println!("\r{}: cancelled", job.file_name()),
            JobStatus::Pending => {}
        },
    );
    println!(
        "\n{} converted, {} failed, {} cancelled.",
        summary.done, summary.failed, summary.cancelled
    );
    if summary.failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
