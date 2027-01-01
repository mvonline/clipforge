//! Desktop GUI (eframe/egui): drag files in, pick a destination, convert.
//!
//! Conversions run on a worker thread; the UI only renders queue state
//! received over a channel, so it never blocks on ffmpeg.

use clipforge::ffmpeg;
use clipforge::preset::Preset;
use clipforge::probe::probe;
use clipforge::queue::{run_queue, Job, JobStatus};
use clipforge::{human_duration, human_size};
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

enum Msg {
    JobUpdated(Job),
    QueueFinished { done: usize, failed: usize, cancelled: usize },
}

pub struct ClipforgeApp {
    jobs: Vec<Job>,
    next_id: u64,
    preset: Preset,
    out_dir: PathBuf,
    running: bool,
    cancel: Arc<AtomicBool>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ffmpeg_status: Result<String, String>,
    notice: Option<String>,
}

impl ClipforgeApp {
    pub fn new(seed_files: Vec<PathBuf>, preset: Preset, out_dir: Option<PathBuf>) -> Self {
        let (tx, rx) = channel();
        let ffmpeg_status = match (ffmpeg::ffmpeg_version(), ffmpeg::ffprobe_version()) {
            (Some(v), Some(_)) => Ok(v),
            (None, _) => Err("ffmpeg not found".to_string()),
            (_, None) => Err("ffprobe not found".to_string()),
        };
        let mut app = ClipforgeApp {
            jobs: Vec::new(),
            next_id: 1,
            preset,
            out_dir: out_dir.unwrap_or_else(default_output_dir),
            running: false,
            cancel: Arc::new(AtomicBool::new(false)),
            tx,
            rx,
            ffmpeg_status,
            notice: None,
        };
        for f in seed_files {
            app.add_file(f);
        }
        app
    }

    fn add_file(&mut self, path: PathBuf) {
        if self.jobs.iter().any(|j| j.input == path) {
            return;
        }
        let mut job = Job::new(self.next_id, path);
        self.next_id += 1;
        // Probe immediately so the queue shows duration/size/estimate.
        match probe(&job.input) {
            Ok(info) => job.info = Some(info),
            Err(e) => {
                job.status = JobStatus::Failed {
                    message: e.to_string(),
                }
            }
        }
        self.jobs.push(job);
    }

    fn start_queue(&mut self) {
        if self.running || self.jobs.is_empty() {
            return;
        }
        // Re-queue anything that previously failed/was cancelled only if
        // the user asks by pressing start again after clearing; finished
        // jobs are skipped by run_queue.
        self.cancel.store(false, Ordering::Relaxed);
        self.running = true;
        self.notice = None;
        let mut jobs: Vec<Job> = self
            .jobs
            .iter()
            .filter(|j| !j.status.is_finished())
            .cloned()
            .collect();
        let preset = self.preset;
        let out_dir = self.out_dir.clone();
        let cancel = Arc::clone(&self.cancel);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let summary = run_queue(&mut jobs, preset, &out_dir, &cancel, &mut |job| {
                let _ = tx.send(Msg::JobUpdated(job.clone()));
            });
            let _ = tx.send(Msg::QueueFinished {
                done: summary.done,
                failed: summary.failed,
                cancelled: summary.cancelled,
            });
        });
    }

    fn drain_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::JobUpdated(updated) => {
                    if let Some(job) = self.jobs.iter_mut().find(|j| j.id == updated.id) {
                        job.status = updated.status;
                        if updated.info.is_some() {
                            job.info = updated.info;
                        }
                    }
                }
                Msg::QueueFinished {
                    done,
                    failed,
                    cancelled,
                } => {
                    self.running = false;
                    self.notice = Some(format!(
                        "Finished: {done} converted, {failed} failed, {cancelled} cancelled."
                    ));
                }
            }
        }
    }
}

fn default_output_dir() -> PathBuf {
    // Next to the user's videos if we can guess, else the home directory.
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let videos = home.join("Videos");
        if videos.is_dir() {
            return videos.join("clipforge");
        }
        return home.join("clipforge-output");
    }
    PathBuf::from("clipforge-output")
}

fn open_folder(path: &PathBuf) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

impl eframe::App for ClipforgeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_messages();
        if self.running {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        // Drag & drop anywhere on the window.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        for path in dropped {
            self.add_file(path);
        }
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());

        egui::TopBottomPanel::top("header").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading("clipforge");
                ui.label("Drop a video, pick a destination, shrink it locally.");
            });
            match &self.ffmpeg_status {
                Ok(v) => {
                    ui.small(format!("Using your system {v}"));
                }
                Err(e) => {
                    ui.colored_label(
                        egui::Color32::from_rgb(200, 60, 60),
                        format!("{e} — clipforge needs FFmpeg installed on this system."),
                    );
                    ui.small(ffmpeg::install_guidance());
                }
            }
            ui.add_space(4.0);
        });

        egui::SidePanel::left("presets")
            .resizable(false)
            .exact_width(290.0)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui.heading("Destination");
                ui.add_space(4.0);
                for preset in Preset::all() {
                    let selected = self.preset == preset;
                    if ui
                        .selectable_label(selected, format!("● {}", preset.label()))
                        .clicked()
                        && !self.running
                    {
                        self.preset = preset;
                    }
                    ui.indent(preset.id(), |ui| {
                        ui.small(preset.description());
                    });
                    ui.add_space(6.0);
                }
                ui.separator();
                ui.label("Output folder");
                ui.small(self.out_dir.display().to_string());
                ui.horizontal(|ui| {
                    if ui.button("Choose…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_directory(&self.out_dir)
                            .pick_folder()
                        {
                            self.out_dir = dir;
                        }
                    }
                    if ui.button("Open folder").clicked() {
                        open_folder(&self.out_dir);
                    }
                });
                ui.add_space(10.0);
                let can_start = !self.running
                    && self.ffmpeg_status.is_ok()
                    && self.jobs.iter().any(|j| !j.status.is_finished());
                if ui
                    .add_enabled(can_start, egui::Button::new("▶  Convert queue"))
                    .clicked()
                {
                    self.start_queue();
                }
                if self.running && ui.button("■  Cancel").clicked() {
                    self.cancel.store(true, Ordering::Relaxed);
                }
                if let Some(notice) = &self.notice {
                    ui.add_space(6.0);
                    ui.label(notice.clone());
                }
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Queue");
                if ui.button("+ Add files…").clicked() {
                    if let Some(files) = rfd::FileDialog::new()
                        .add_filter(
                            "Video",
                            &[
                                "mp4", "mov", "mkv", "webm", "avi", "m4v", "mpg", "mpeg",
                                "wmv", "flv", "3gp", "ts",
                            ],
                        )
                        .pick_files()
                    {
                        for f in files {
                            self.add_file(f);
                        }
                    }
                }
                if !self.running
                    && ui.button("Clear finished").clicked()
                {
                    self.jobs.retain(|j| !j.status.is_finished());
                }
            });
            ui.separator();

            if self.jobs.is_empty() {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.heading(if hovering {
                        "Release to add"
                    } else {
                        "Drag video files here"
                    });
                    ui.label("or use “Add files…”. Everything is converted on this computer — nothing is uploaded.");
                });
                return;
            }

            egui::ScrollArea::vertical().show(ui, |ui| {
                let preset = self.preset;
                for job in &self.jobs {
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.strong(job.file_name());
                            ui.label(format!("· {}", job.status.label()));
                        });
                        if let Some(info) = &job.info {
                            let dims = info.dimensions().unwrap_or_else(|| "audio".into());
                            let codec = info
                                .video_codec
                                .clone()
                                .unwrap_or_else(|| info.audio_codec.clone().unwrap_or_default());
                            let (lo, hi) = preset.estimate_size(info);
                            ui.small(format!(
                                "{} · {} · {} · {}  →  estimated {} – {}",
                                human_duration(info.duration_secs),
                                dims,
                                codec,
                                human_size(info.size_bytes),
                                human_size(lo),
                                human_size(hi),
                            ));
                            if info.has_subtitles() {
                                ui.small("Embedded subtitles available");
                            }
                        }
                        match &job.status {
                            JobStatus::Running { fraction } => {
                                ui.add(
                                    egui::ProgressBar::new(*fraction)
                                        .show_percentage()
                                        .animate(true),
                                );
                            }
                            JobStatus::Done { output } => {
                                let size = std::fs::metadata(output)
                                    .map(|m| human_size(m.len()))
                                    .unwrap_or_default();
                                ui.small(format!("→ {} ({size})", output.display()));
                                ui.add(egui::ProgressBar::new(1.0).show_percentage());
                            }
                            JobStatus::Failed { message } => {
                                ui.colored_label(
                                    egui::Color32::from_rgb(200, 60, 60),
                                    message.lines().next().unwrap_or("failed"),
                                );
                            }
                            JobStatus::Pending => {
                                ui.add(egui::ProgressBar::new(0.0));
                            }
                            JobStatus::Cancelled => {
                                ui.small("Cancelled — partial file removed.");
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        });
    }
}

pub fn run(seed_files: Vec<PathBuf>, preset: Preset, out_dir: Option<PathBuf>) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([860.0, 560.0])
            .with_drag_and_drop(true)
            .with_title("clipforge — shrink videos locally"),
        ..Default::default()
    };
    eframe::run_native(
        "clipforge",
        options,
        Box::new(move |_cc| Ok(Box::new(ClipforgeApp::new(seed_files, preset, out_dir)))),
    )
}
