//! Parsing of `ffmpeg -progress pipe:1` output.
//!
//! ffmpeg emits `key=value` lines in blocks terminated by
//! `progress=continue` or `progress=end`. Note the historical quirk:
//! `out_time_ms` is actually reported in **microseconds**, same as
//! `out_time_us`.

/// One parsed progress block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    /// Seconds of output produced so far.
    pub out_time_secs: f64,
    /// Encoding speed relative to realtime, when reported (`speed=1.5x`).
    pub speed: Option<f64>,
    /// True on the final block (`progress=end`).
    pub finished: bool,
}

impl Progress {
    /// Fraction complete in `0.0..=1.0`, given the expected duration.
    pub fn fraction(&self, total_secs: f64) -> f32 {
        if self.finished {
            return 1.0;
        }
        if total_secs <= 0.0 {
            return 0.0;
        }
        (self.out_time_secs / total_secs).clamp(0.0, 1.0) as f32
    }
}

/// Incremental parser: feed it lines, it yields a [`Progress`] per block.
#[derive(Debug, Default)]
pub struct ProgressParser {
    out_time_secs: f64,
    speed: Option<f64>,
}

impl ProgressParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one line. Returns `Some` when a block completes.
    pub fn feed_line(&mut self, line: &str) -> Option<Progress> {
        let (key, value) = line.trim().split_once('=')?;
        match key {
            "out_time_us" | "out_time_ms" => {
                // Both are microseconds (yes, even the one called _ms).
                if let Ok(us) = value.parse::<i64>() {
                    self.out_time_secs = (us as f64 / 1_000_000.0).max(0.0);
                }
            }
            "out_time" => {
                if let Some(secs) = parse_timestamp(value) {
                    self.out_time_secs = secs;
                }
            }
            "speed" => {
                self.speed = value.trim_end_matches('x').parse::<f64>().ok();
            }
            "progress" => {
                return Some(Progress {
                    out_time_secs: self.out_time_secs,
                    speed: self.speed,
                    finished: value == "end",
                });
            }
            _ => {}
        }
        None
    }
}

/// Parse an ffmpeg `HH:MM:SS.micro` timestamp.
fn parse_timestamp(s: &str) -> Option<f64> {
    let mut parts = s.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let sec: f64 = parts.next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_progress_blocks() {
        let mut p = ProgressParser::new();
        assert!(p.feed_line("frame=120").is_none());
        assert!(p.feed_line("out_time_us=5000000").is_none());
        assert!(p.feed_line("speed=2.5x").is_none());
        let prog = p.feed_line("progress=continue").unwrap();
        assert_eq!(prog.out_time_secs, 5.0);
        assert_eq!(prog.speed, Some(2.5));
        assert!(!prog.finished);
        assert_eq!(prog.fraction(10.0), 0.5);

        p.feed_line("out_time_ms=10000000"); // microseconds despite the name
        let end = p.feed_line("progress=end").unwrap();
        assert!(end.finished);
        assert_eq!(end.fraction(10.0), 1.0);
    }

    #[test]
    fn fraction_clamps_and_handles_unknown_duration() {
        let prog = Progress {
            out_time_secs: 99.0,
            speed: None,
            finished: false,
        };
        assert_eq!(prog.fraction(10.0), 1.0);
        assert_eq!(prog.fraction(0.0), 0.0);
    }

    #[test]
    fn parses_out_time_timestamp() {
        let mut p = ProgressParser::new();
        p.feed_line("out_time=00:01:23.500000");
        let prog = p.feed_line("progress=continue").unwrap();
        assert!((prog.out_time_secs - 83.5).abs() < 0.001);
    }
}
