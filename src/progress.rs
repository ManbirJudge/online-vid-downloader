use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use indicatif::style::ProgressTracker;
use indicatif::{HumanBytes, ProgressBar, ProgressState, ProgressStyle};

// ---
#[derive(Clone)]
pub struct ChunkBar {
    pub pb: ProgressBar,
    bytes: Arc<AtomicU64>,
}

impl ChunkBar {
    pub fn new(chunks: u64) -> Self {
        let bytes = Arc::new(AtomicU64::new(0));

        let style = ProgressStyle::with_template(
            "{spinner} |{bar:24}| {percent:>3}%  {pos}/{len}  {bytes_done}  {elapsed_precise}  ETA {eta_precise}  {byte_speed}  {msg}",
        ).unwrap()
            .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏✔")
            .progress_chars("█▒░")
            .with_key("bytes_done", {
                let bytes = bytes.clone();
                move |_: &ProgressState, w: &mut dyn std::fmt::Write| {
                    let _ = write!(w, "{}", HumanBytes(bytes.load(Ordering::Relaxed)));
                }
            })
            .with_key("byte_speed", ByteSpeed::new(bytes.clone()));

        let pb = ProgressBar::new(chunks).with_style(style);
        pb.enable_steady_tick(Duration::from_millis(200));

        Self { pb, bytes }
    }

    pub fn add_bytes(&self, n: u64) {
        self.bytes.fetch_add(n, Ordering::Relaxed);
    }

    pub fn chunk_done(&self) {
        self.pb.inc(1);
    }
}

// ---
#[derive(Clone)]
struct ByteSpeed {
    bytes: Arc<AtomicU64>,
    samples: VecDeque<(Instant, u64)>,
}

impl ByteSpeed {
    const WINDOW: Duration = Duration::from_secs(3);
    fn new(bytes: Arc<AtomicU64>) -> Self {
        Self { bytes, samples: VecDeque::new() }
    }
}

impl ProgressTracker for ByteSpeed {
    fn clone_box(&self) -> Box<dyn ProgressTracker> {
        Box::new(self.clone())
    }
    fn tick(&mut self, _: &ProgressState, now: Instant) {
        self.samples.push_back((now, self.bytes.load(Ordering::Relaxed)));
        while self.samples.len() > 2 && now - self.samples[0].0 > Self::WINDOW {
            self.samples.pop_front();
        }
    }

    fn reset(&mut self, _: &ProgressState, _: Instant) {
        self.samples.clear();
    }

    fn write(&self, _: &ProgressState, w: &mut dyn std::fmt::Write) {
        let rate = match (self.samples.front(), self.samples.back()) {
            (Some(&(t0, b0)), Some(&(t1, b1))) if t1 > t0 => (b1 - b0) as f64 / (t1 - t0).as_secs_f64(),
            _ => 0.0,
        };
        let _ = write!(w, "{}/s", HumanBytes(rate as u64));
    }
}