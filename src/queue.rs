//! Batch queue: convert many files with one preset, sequentially.
//!
//! A failure on one file never stops the rest of the queue; each job
//! reports its own status. Cancelling stops the current job and marks
//! the remaining ones cancelled.

use crate::convert::convert_with_info;
use crate::preset::Preset;
use crate::probe::{probe, MediaInfo};
use crate::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum JobStatus {
    Pending,
    Running { fraction: f32 },
    Done { output: PathBuf },
    Failed { message: String },
    Cancelled,
}

impl JobStatus {
    pub fn label(&self) -> &'static str {
        match self {
            JobStatus::Pending => "Waiting",
            JobStatus::Running { .. } => "Converting",
            JobStatus::Done { .. } => "Done",
            JobStatus::Failed { .. } => "Failed",
            JobStatus::Cancelled => "Cancelled",
        }
    }
    pub fn is_finished(&self) -> bool {
        matches!(
            self,
            JobStatus::Done { .. } | JobStatus::Failed { .. } | JobStatus::Cancelled
        )
    }
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: u64,
    pub input: PathBuf,
    /// Filled in when the file is added (GUI) or when the job starts.
    pub info: Option<MediaInfo>,
    pub status: JobStatus,
}

impl Job {
    pub fn new(id: u64, input: PathBuf) -> Self {
        Job {
            id,
            input,
            info: None,
            status: JobStatus::Pending,
        }
    }
    pub fn file_name(&self) -> String {
        self.input
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.input.display().to_string())
    }
}

/// Summary counts after a queue run.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct QueueSummary {
    pub done: usize,
    pub failed: usize,
    pub cancelled: usize,
}

/// Run all pending jobs in order. `on_update` is called with a snapshot
/// of the job whenever its status changes (including progress ticks).
pub fn run_queue(
    jobs: &mut [Job],
    preset: Preset,
    out_dir: &Path,
    cancel: &Arc<AtomicBool>,
    on_update: &mut dyn FnMut(&Job),
) -> QueueSummary {
    let mut summary = QueueSummary::default();
    for job in jobs.iter_mut() {
        if job.status.is_finished() {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            job.status = JobStatus::Cancelled;
            summary.cancelled += 1;
            on_update(job);
            continue;
        }
        job.status = JobStatus::Running { fraction: 0.0 };
        on_update(job);

        let info = match job.info.clone() {
            Some(info) => Ok(info),
            None => probe(&job.input),
        };
        let result = info.and_then(|info| {
            job.info = Some(info.clone());
            let job_id = job.id;
            let input = job.input.clone();
            let mut last = -1.0f32;
            convert_with_info(&info, preset, out_dir, cancel, &mut |fraction| {
                // Throttle UI updates to whole-percent steps.
                if (fraction - last).abs() >= 0.01 || fraction >= 1.0 {
                    last = fraction;
                    on_update(&Job {
                        id: job_id,
                        input: input.clone(),
                        info: Some(info.clone()),
                        status: JobStatus::Running { fraction },
                    });
                }
            })
        });

        job.status = match result {
            Ok(output) => {
                summary.done += 1;
                JobStatus::Done { output }
            }
            Err(Error::Cancelled) => {
                summary.cancelled += 1;
                JobStatus::Cancelled
            }
            Err(e) => {
                summary.failed += 1;
                JobStatus::Failed {
                    message: e.to_string(),
                }
            }
        };
        on_update(job);
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_labels_and_finished() {
        assert_eq!(JobStatus::Pending.label(), "Waiting");
        assert!(!JobStatus::Running { fraction: 0.5 }.is_finished());
        assert!(JobStatus::Cancelled.is_finished());
    }
}
