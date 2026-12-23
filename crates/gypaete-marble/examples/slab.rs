//! Draws slabs to look at them, and says how long a tile takes.
//!
//! `cargo run --release -p gypaete-marble --example slab -- <directory>`
//! writes `marble-<seed>.bmp` and `porphyry-<seed>.bmp` there.

use std::path::PathBuf;
use std::time::Instant;

use gypaete_marble::{Cut, Slab, Stone, tile};

const SIDE: u32 = 640;

fn main() -> std::io::Result<()> {
    let directory = PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(|| ".".into()));
    for seed in 1..=4 {
        for (name, stone) in [("marble", Stone::MARBLE), ("porphyry", Stone::PORPHYRY)] {
            let cut = Cut {
                column: 0,
                row: 0,
                side: SIDE,
                margin: 0,
                scale: 1.,
            };
            let pixels = tile(Slab::with_veins(seed, 640., 640.), &stone, cut);
            std::fs::write(
                directory.join(format!("{name}-{seed}.bmp")),
                bitmap(&pixels),
            )?;
        }
    }

    let started = Instant::now();
    let count = 32;
    for column in 0..count {
        let cut = Cut {
            column,
            row: 0,
            side: 256,
            margin: 1,
            scale: 1.,
        };
        std::hint::black_box(tile(Slab::new(1), &Stone::MARBLE, cut));
    }
    println!(
        "one tile of 256 pixels: {:.1} ms",
        started.elapsed().as_secs_f64() * 1000. / f64::from(count)
    );
    Ok(())
}

/// The pixels of a square as a bitmap file, which holds them as they are.
fn bitmap(pixels: &[u8]) -> Vec<u8> {
    const HEADER: u32 = 54;
    let mut file = b"BM".to_vec();
    file.extend((HEADER + SIDE * SIDE * 4).to_le_bytes());
    file.extend([0; 4]);
    file.extend(HEADER.to_le_bytes());
    file.extend(40_u32.to_le_bytes());
    file.extend(SIDE.to_le_bytes());
    // From the top, which is what a negative height says.
    file.extend((-(SIDE as i32)).to_le_bytes());
    file.extend(1_u16.to_le_bytes());
    file.extend(32_u16.to_le_bytes());
    file.extend([0; 24]);
    file.extend(pixels);
    file
}
