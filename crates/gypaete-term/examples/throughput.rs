//! Measures how fast the emulator consumes program output and how long a
//! snapshot takes. Run it optimized, or the numbers mean nothing:
//!
//! ```text
//! cargo run --release -p gypaete-term --example throughput
//! ```

use std::fmt::Write as _;
use std::time::Instant;

use gypaete_term::{Emulator, EmulatorConfig, GridSize, Snapshot};

/// Chunk size the terminal reads its pseudo-terminal with.
const CHUNK_BYTES: usize = 64 * 1024;
const TOTAL_BYTES: usize = 64 * 1024 * 1024;
const SNAPSHOTS: u32 = 10_000;

fn main() {
    let size = GridSize::new(200, 60);
    println!(
        "grid {}x{}, {} MiB per workload, {SNAPSHOTS} snapshots",
        size.cols,
        size.rows,
        TOTAL_BYTES / (1024 * 1024)
    );
    measure("plain text", &plain_text(), size);
    measure("colored text", &colored_text(), size);
}

fn measure(name: &str, pattern: &[u8], size: GridSize) {
    let mut emulator = Emulator::new(size, EmulatorConfig::default());
    let mut chunk = Vec::with_capacity(CHUNK_BYTES);
    while chunk.len() < CHUNK_BYTES {
        chunk.extend_from_slice(pattern);
    }

    let started = Instant::now();
    let mut consumed = 0;
    while consumed < TOTAL_BYTES {
        emulator.advance(&chunk);
        // What the terminal does after each chunk it reads.
        drop(emulator.take_events());
        consumed += chunk.len();
    }
    let parsing = started.elapsed();

    let mut snapshot = Snapshot::default();
    let started = Instant::now();
    for _ in 0..SNAPSHOTS {
        emulator.snapshot(&mut snapshot);
    }
    let per_snapshot = started.elapsed() / SNAPSHOTS;

    println!(
        "  {name:<13} {:>6.0} MiB/s   snapshot {:>5.1} µs",
        consumed as f64 / (1024.0 * 1024.0) / parsing.as_secs_f64(),
        per_snapshot.as_secs_f64() * 1e6
    );
}

/// Lines of numbers, like the output of `seq`.
fn plain_text() -> Vec<u8> {
    let mut text = String::new();
    for number in 0..2_000 {
        let _ = write!(text, "{number} lorem ipsum dolor sit amet\r\n");
    }
    text.into_bytes()
}

/// Lines where every word changes color and style, like a build log or a
/// full-screen program redrawing itself.
fn colored_text() -> Vec<u8> {
    let mut text = String::new();
    for number in 0..2_000 {
        let _ = write!(
            text,
            "\x1b[1;3{}m{number}\x1b[0m \x1b[38;5;{}mlorem\x1b[0m \x1b[38;2;{};120;200mipsum\x1b[0m \x1b[4mdolor\x1b[0m\r\n",
            number % 8,
            number % 256,
            number % 256
        );
    }
    text.into_bytes()
}
