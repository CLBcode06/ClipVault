//! Reproducible allocation/timing benchmark for the two replay-save hot paths.
//!
//! Run: cargo bench --bench replay_memory
//! Optional: cargo bench --bench replay_memory -- 600 3200 6400
//! Arguments are chunk_count, source_samples_per_chunk, target_samples_per_chunk.
// The benchmark shares the application's allocation helpers; the rest of that module
// (memory accounting, tests) is unused here.
#[allow(dead_code)]
#[path = "../src/replay_memory.rs"]
mod replay_memory;

use replay_memory::{reuse_audio_chunk, take_replay_queues};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::VecDeque;
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

struct CountingAllocator;
static TRACK: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = System.alloc(layout);
        if TRACK.load(Ordering::Relaxed) && !ptr.is_null() {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
            BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = System.realloc(ptr, layout, new_size);
        if TRACK.load(Ordering::Relaxed) && !new_ptr.is_null() {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
            BYTES.fetch_add(new_size, Ordering::Relaxed);
        }
        new_ptr
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn reset_and_start() {
    ALLOCS.store(0, Ordering::Relaxed);
    BYTES.store(0, Ordering::Relaxed);
    TRACK.store(true, Ordering::SeqCst);
}
fn stop_and_read() -> (usize, usize) {
    TRACK.store(false, Ordering::SeqCst);
    (
        ALLOCS.load(Ordering::Relaxed),
        BYTES.load(Ordering::Relaxed),
    )
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let chunks = args
        .first()
        .and_then(|v| v.parse().ok())
        .unwrap_or(300usize);
    let source_samples = args
        .get(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(3200usize);
    let target_samples = args
        .get(2)
        .and_then(|v| v.parse().ok())
        .unwrap_or(6400usize);
    assert!(chunks > 0 && source_samples > 0 && target_samples >= source_samples);

    println!("ClipVault replay-memory benchmark (release profile)");
    println!("chunks={chunks} source_samples={source_samples} target_samples={target_samples}");
    println!("Counts include alloc + realloc calls and requested bytes; setup is excluded.");

    // Baseline queue drain: drain(..).collect() allocates output vectors and retains
    // the original VecDeque backing stores in the live buffer.
    let mut old_frames: VecDeque<Vec<u8>> = VecDeque::with_capacity(chunks);
    let mut old_audio: VecDeque<Vec<i16>> = VecDeque::with_capacity(chunks);
    for i in 0..chunks {
        old_frames.push_back(vec![i as u8; 64]);
        old_audio.push_back(vec![i as i16; 16]);
    }
    let old_frame_capacity = old_frames.capacity();
    let old_audio_capacity = old_audio.capacity();
    reset_and_start();
    let start = Instant::now();
    let old_drained_frames: Vec<_> = old_frames.drain(..).collect();
    let old_drained_audio: Vec<_> = old_audio.drain(..).collect();
    let old_drain_elapsed = start.elapsed();
    let (old_drain_allocs, old_drain_bytes) = stop_and_read();
    black_box((&old_drained_frames, &old_drained_audio));

    let mut new_frames: VecDeque<Vec<u8>> = VecDeque::with_capacity(chunks);
    let mut new_audio: VecDeque<Vec<i16>> = VecDeque::with_capacity(chunks);
    for i in 0..chunks {
        new_frames.push_back(vec![i as u8; 64]);
        new_audio.push_back(vec![i as i16; 16]);
    }
    let new_frame_capacity = new_frames.capacity();
    let new_audio_capacity = new_audio.capacity();
    reset_and_start();
    let start = Instant::now();
    let (new_drained_frames, new_drained_audio) =
        take_replay_queues(&mut new_frames, &mut new_audio);
    let new_drain_elapsed = start.elapsed();
    let (new_drain_allocs, new_drain_bytes) = stop_and_read();
    black_box((&new_drained_frames, &new_drained_audio));

    println!("drain baseline: allocs={old_drain_allocs} bytes={old_drain_bytes} time_ns={} live_queue_capacity={}/{} slots",
        old_drain_elapsed.as_nanos(), old_frames.capacity(), old_audio.capacity());
    println!("drain optimized: allocs={new_drain_allocs} bytes={new_drain_bytes} time_ns={} live_queue_capacity={}/{} slots",
        new_drain_elapsed.as_nanos(), new_frames.capacity(), new_audio.capacity());
    println!("drain initial capacities: baseline={old_frame_capacity}/{old_audio_capacity}, optimized={new_frame_capacity}/{new_audio_capacity}");

    // Baseline is the original per-chunk clone + resize. Optimized path calls the
    // same helper used by encoder.rs, reusing a single Vec across every chunk.
    let source = vec![7i16; source_samples];
    let input: Vec<Vec<i16>> = (0..chunks).map(|_| source.clone()).collect();
    reset_and_start();
    let start = Instant::now();
    for chunk in &input {
        let mut pcm = chunk.clone();
        if pcm.len() < target_samples {
            pcm.resize(target_samples, 0);
        }
        black_box(pcm);
    }
    let old_audio_elapsed = start.elapsed();
    let (old_audio_allocs, old_audio_bytes) = stop_and_read();

    let mut scratch = Vec::new();
    reset_and_start();
    let start = Instant::now();
    for chunk in &input {
        reuse_audio_chunk(&mut scratch, chunk, target_samples);
        black_box(&scratch);
    }
    let new_audio_elapsed = start.elapsed();
    let (new_audio_allocs, new_audio_bytes) = stop_and_read();

    println!(
        "audio baseline: allocs={old_audio_allocs} bytes={old_audio_bytes} time_us={}",
        old_audio_elapsed.as_micros()
    );
    println!(
        "audio optimized: allocs={new_audio_allocs} bytes={new_audio_bytes} time_us={}",
        new_audio_elapsed.as_micros()
    );
    println!(
        "audio allocation reduction: {:.2}%",
        if old_audio_allocs == 0 {
            0.0
        } else {
            100.0 * (1.0 - new_audio_allocs as f64 / old_audio_allocs as f64)
        }
    );
    println!("Note: this isolates allocation churn; it does not measure process RSS or end-to-end capture memory.");
}
