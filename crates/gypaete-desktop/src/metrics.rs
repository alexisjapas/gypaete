//! Measurements behind the performance budgets (see `docs/architecture.md`).
//!
//! Two durations are sampled:
//!
//! - *frame build*: the time the terminal element spends preparing and
//!   issuing the drawing commands of one frame, on the UI thread;
//! - *input latency*: from the moment input is sent to the program until the
//!   end of the first frame built after the program's reaction arrived.
//!
//! Both stop where our code hands the frame to GPUI. What happens after
//! (GPU rendering, the compositor, the display) is not included: measuring it
//! needs a camera or compositor support, not a timer.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub(crate) struct Metrics {
    started: Instant,
    frame_build: Samples,
    input_latency: Samples,
    /// Oldest input not yet followed by a frame showing its effect.
    pending_input: Option<Instant>,
    /// Whether the program produced output since `pending_input`.
    output_since_input: bool,
}

impl Metrics {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            started: now,
            frame_build: Samples::default(),
            input_latency: Samples::default(),
            pending_input: None,
            output_since_input: false,
        }
    }

    pub(crate) fn input_sent(&mut self, now: Instant) {
        if self.pending_input.is_none() {
            self.pending_input = Some(now);
            self.output_since_input = false;
        }
    }

    pub(crate) fn output_received(&mut self) {
        if self.pending_input.is_some() {
            self.output_since_input = true;
        }
    }

    pub(crate) fn frame_built(&mut self, build_time: Duration, now: Instant) {
        self.frame_build.push(build_time);
        if self.output_since_input
            && let Some(sent) = self.pending_input.take()
        {
            self.input_latency.push(now.saturating_duration_since(sent));
            self.output_since_input = false;
        }
    }

    pub(crate) fn report(&self, now: Instant) -> String {
        let mut report = String::new();
        let _ = writeln!(
            report,
            "gypaete-desktop metrics ({} build)",
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            }
        );
        let _ = writeln!(
            report,
            "  run time       {:.1} s",
            now.saturating_duration_since(self.started).as_secs_f64()
        );
        let _ = writeln!(report, "  frame build    {}", self.frame_build.summary());
        let _ = writeln!(report, "  input latency  {}", self.input_latency.summary());
        match resident_memory_kib() {
            Some(memory) => {
                let _ = writeln!(
                    report,
                    "  memory (RSS)   {:.1} MiB now, {:.1} MiB peak",
                    memory.current as f64 / 1024.0,
                    memory.peak as f64 / 1024.0
                );
            }
            None => {
                let _ = writeln!(report, "  memory (RSS)   unavailable on this platform");
            }
        }
        report
    }
}

/// Durations, kept whole so percentiles are exact. A session of several hours
/// at 120 frames per second stays within a few megabytes.
#[derive(Debug, Default)]
struct Samples(Vec<Duration>);

impl Samples {
    fn push(&mut self, sample: Duration) {
        self.0.push(sample);
    }

    /// Returns the smallest sample that is at least as large as `percent` of
    /// all samples (nearest-rank percentile), or `None` without samples.
    fn percentile(sorted: &[Duration], percent: u32) -> Option<Duration> {
        let rank = (sorted.len() * percent as usize).div_ceil(100).max(1);
        sorted.get(rank - 1).copied()
    }

    fn summary(&self) -> String {
        let mut sorted = self.0.clone();
        sorted.sort_unstable();
        let (Some(p50), Some(p95), Some(p99), Some(max)) = (
            Self::percentile(&sorted, 50),
            Self::percentile(&sorted, 95),
            Self::percentile(&sorted, 99),
            sorted.last().copied(),
        ) else {
            return "no sample".to_owned();
        };
        let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
        format!(
            "p50 {:.2} ms, p95 {:.2} ms, p99 {:.2} ms, max {:.2} ms ({} samples)",
            ms(p50),
            ms(p95),
            ms(p99),
            ms(max),
            sorted.len()
        )
    }
}

struct ResidentMemory {
    current: u64,
    peak: u64,
}

/// Reads the resident set size of this process, in kibibytes.
#[cfg(target_os = "linux")]
fn resident_memory_kib() -> Option<ResidentMemory> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))?
            .trim()
            .strip_suffix("kB")?
            .trim()
            .parse::<u64>()
            .ok()
    };
    Some(ResidentMemory {
        current: field("VmRSS:")?,
        peak: field("VmHWM:")?,
    })
}

#[cfg(not(target_os = "linux"))]
fn resident_memory_kib() -> Option<ResidentMemory> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let sorted: Vec<Duration> = (1..=100).map(ms).collect();
        assert_eq!(Samples::percentile(&sorted, 50), Some(ms(50)));
        assert_eq!(Samples::percentile(&sorted, 95), Some(ms(95)));
        assert_eq!(Samples::percentile(&sorted, 99), Some(ms(99)));
        assert_eq!(Samples::percentile(&[ms(7)], 50), Some(ms(7)));
        assert_eq!(Samples::percentile(&[], 50), None);
    }

    #[test]
    fn latency_runs_from_input_to_the_frame_showing_its_effect() {
        let start = Instant::now();
        let mut metrics = Metrics::new(start);

        metrics.input_sent(start + ms(10));
        // A frame built before the program reacted shows nothing new.
        metrics.frame_built(ms(1), start + ms(12));
        assert!(metrics.input_latency.0.is_empty());

        metrics.output_received();
        metrics.frame_built(ms(1), start + ms(18));
        assert_eq!(metrics.input_latency.0, [ms(8)]);

        // Output nobody asked for is not a reaction to input.
        metrics.output_received();
        metrics.frame_built(ms(1), start + ms(30));
        assert_eq!(metrics.input_latency.0.len(), 1);
        assert_eq!(metrics.frame_build.0.len(), 3);
    }

    #[test]
    fn latency_is_measured_from_the_oldest_pending_input() {
        let start = Instant::now();
        let mut metrics = Metrics::new(start);

        metrics.input_sent(start + ms(10));
        metrics.input_sent(start + ms(14));
        metrics.output_received();
        metrics.frame_built(ms(1), start + ms(20));

        assert_eq!(metrics.input_latency.0, [ms(10)]);
    }

    #[test]
    fn report_mentions_every_measure() {
        let start = Instant::now();
        let mut metrics = Metrics::new(start);
        metrics.frame_built(ms(2), start + ms(2));

        let report = metrics.report(start + ms(1500));
        assert!(report.contains("run time       1.5 s"), "{report}");
        assert!(report.contains("frame build    p50 2.00 ms"), "{report}");
        assert!(report.contains("input latency  no sample"), "{report}");
        assert!(report.contains("memory (RSS)"), "{report}");
    }
}
