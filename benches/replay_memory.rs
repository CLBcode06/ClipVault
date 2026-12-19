//! Reproducible allocation/timing benchmark for the two replay-save hot paths, plus the
//! after-save memory retention check.
//!
//! Run: cargo bench --bench replay_memory
//! Options: `--runs N` (default 5) repeats each measurement and reports the median and
//! the min..max range, because single timing runs on a desktop are noisy.
//! Optional positional args: `-- <chunk_count> <source_samples> <target_samples>`
//! (defaults 300 3200 6400).
//!
//! Environment details (OS, rustc, CPU count, build profile) are printed with the results.
//!
//! The benchmark shares the application's allocation helpers; the rest of that module
//! (memory accounting, tests) is partly unused here.
#[allow(dead_code)]
#[path = "../src/replay_memory.rs"]
mod replay_memory;

use replay_memory::{reuse_audio_chunk, take_replay_queues, ReplayMemory};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::VecDeque;
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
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

/// One timed run: (alloc count, requested bytes, elapsed nanoseconds).
#[derive(Clone, Copy)]
struct Sample {
    allocs: usize,
    bytes: usize,
    nanos: u128,
}

fn median(values: &mut [u128]) -> u128 {
    values.sort_unstable();
    let n = values.len();
    if n == 0 {
        return 0;
    }
    if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2
    }
}

/// Run `f` `runs` times and print median + min..max of the allocation count, bytes and time.
/// Allocations and bytes are deterministic; the timing spread is the interesting part.
fn measure(runs: usize, label: &str, mut f: impl FnMut() -> Sample) -> Vec<Sample> {
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        samples.push(f());
    }
    let mut times: Vec<u128> = samples.iter().map(|s| s.nanos).collect();
    let med = median(&mut times);
    let min = *times.first().unwrap_or(&0);
    let max = *times.last().unwrap_or(&0);
    let allocs = samples.first().map(|s| s.allocs).unwrap_or(0);
    let bytes = samples.first().map(|s| s.bytes).unwrap_or(0);
    let deterministic = samples
        .iter()
        .all(|s| s.allocs == allocs && s.bytes == bytes);
    println!(
        "{label}: allocs={allocs} bytes={bytes} time_ns median={med} min={min} max={max} (runs={runs}, allocs/bytes deterministic={deterministic})"
    );
    samples
}

fn drain_baseline(chunks: usize) -> (Sample, usize, usize) {
    let mut frames: VecDeque<Vec<u8>> = VecDeque::with_capacity(chunks);
    let mut audio: VecDeque<Vec<i16>> = VecDeque::with_capacity(chunks);
    for i in 0..chunks {
        frames.push_back(vec![i as u8; 64]);
        audio.push_back(vec![i as i16; 16]);
    }
    reset_and_start();
    let start = Instant::now();
    let drained_frames: Vec<_> = frames.drain(..).collect();
    let drained_audio: Vec<_> = audio.drain(..).collect();
    let nanos = start.elapsed().as_nanos();
    let (allocs, bytes) = stop_and_read();
    black_box((&drained_frames, &drained_audio));
    let live = (frames.capacity(), audio.capacity());
    (
        Sample {
            allocs,
            bytes,
            nanos,
        },
        live.0,
        live.1,
    )
}

fn drain_optimized(chunks: usize) -> (Sample, usize, usize) {
    let mut frames: VecDeque<Vec<u8>> = VecDeque::with_capacity(chunks);
    let mut audio: VecDeque<Vec<i16>> = VecDeque::with_capacity(chunks);
    for i in 0..chunks {
        frames.push_back(vec![i as u8; 64]);
        audio.push_back(vec![i as i16; 16]);
    }
    reset_and_start();
    let start = Instant::now();
    let (drained_frames, drained_audio) = take_replay_queues(&mut frames, &mut audio);
    let nanos = start.elapsed().as_nanos();
    let (allocs, bytes) = stop_and_read();
    black_box((&drained_frames, &drained_audio));
    let live = (frames.capacity(), audio.capacity());
    (
        Sample {
            allocs,
            bytes,
            nanos,
        },
        live.0,
        live.1,
    )
}

fn audio_baseline(input: &[Vec<i16>], target_samples: usize) -> Sample {
    reset_and_start();
    let start = Instant::now();
    for chunk in input {
        let mut pcm = chunk.clone();
        if pcm.len() < target_samples {
            pcm.resize(target_samples, 0);
        }
        black_box(pcm);
    }
    let nanos = start.elapsed().as_nanos();
    let (allocs, bytes) = stop_and_read();
    Sample {
        allocs,
        bytes,
        nanos,
    }
}

fn audio_optimized(input: &[Vec<i16>], target_samples: usize) -> Sample {
    let mut scratch = Vec::new();
    reset_and_start();
    let start = Instant::now();
    for chunk in input {
        reuse_audio_chunk(&mut scratch, chunk, target_samples);
        black_box(&scratch);
    }
    let nanos = start.elapsed().as_nanos();
    let (allocs, bytes) = stop_and_read();
    Sample {
        allocs,
        bytes,
        nanos,
    }
}

fn command_version(program: &str, args: &[&str]) -> String {
    std::process::Command::new(program)
        .args(args)
        .output()
        .ok()
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .replace(['\r', '\n'], " ")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

fn print_environment(runs: usize) {
    println!("ClipVault replay-memory benchmark");
    println!(
        "environment: os={} arch={} profile={} cpus={} runs={runs}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(0),
    );
    println!(
        "environment: rustc={} cargo_pkg={}",
        command_version("rustc", &["--version"]),
        env!("CARGO_PKG_VERSION")
    );
    println!(
        "environment: windows={}",
        command_version("cmd", &["/C", "ver"])
    );
}

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    // `--runs N` may appear anywhere; the remaining args are positional (chunks, source, target).
    let mut runs = 5usize;
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0;
    while i < raw_args.len() {
        if raw_args[i] == "--runs" {
            runs = raw_args
                .get(i + 1)
                .and_then(|v| v.parse().ok())
                .filter(|n: &usize| *n > 0)
                .unwrap_or(runs);
            i += 2;
            continue;
        }
        positional.push(raw_args[i].clone());
        i += 1;
    }
    let chunks = positional
        .first()
        .and_then(|v| v.parse().ok())
        .unwrap_or(300usize);
    let source_samples = positional
        .get(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(3200usize);
    let target_samples = positional
        .get(2)
        .and_then(|v| v.parse().ok())
        .unwrap_or(6400usize);
    assert!(chunks > 0 && source_samples > 0 && target_samples >= source_samples);

    print_environment(runs);
    println!("chunks={chunks} source_samples={source_samples} target_samples={target_samples}");
    println!("Counts include alloc + realloc calls and requested bytes; setup is excluded.");
    println!("Timing is reported as median and min..max over {runs} runs (single runs are noisy).");

    // 1. Queue drain: baseline drain(..).collect() vs take_replay_queues (ownership move).
    let mut baseline_drain = Vec::with_capacity(runs);
    let mut optimized_drain = Vec::with_capacity(runs);
    let mut baseline_live = (0usize, 0usize);
    let mut optimized_live = (0usize, 0usize);
    for _ in 0..runs {
        let (sample, f, a) = drain_baseline(chunks);
        baseline_drain.push(sample);
        baseline_live = (f, a);
        let (sample, f, a) = drain_optimized(chunks);
        optimized_drain.push(sample);
        optimized_live = (f, a);
    }
    let report = |label: &str, samples: &[Sample], live: (usize, usize)| {
        let mut times: Vec<u128> = samples.iter().map(|s| s.nanos).collect();
        let med = median(&mut times);
        let min = *times.first().unwrap_or(&0);
        let max = *times.last().unwrap_or(&0);
        let (allocs, bytes) = samples
            .first()
            .map(|s| (s.allocs, s.bytes))
            .unwrap_or((0, 0));
        println!(
            "{label}: allocs={allocs} bytes={bytes} time_ns median={med} min={min} max={max} (runs={runs}) live_queue_capacity={}/{} slots",
            live.0, live.1
        );
    };
    report("drain baseline", &baseline_drain, baseline_live);
    report("drain optimized", &optimized_drain, optimized_live);
    println!(
        "drain after-save retention: baseline keeps {} live queue slots allocated after the drain, optimized keeps {}",
        baseline_live.0 + baseline_live.1,
        optimized_live.0 + optimized_live.1
    );

    // 2. Audio chunk preparation: baseline clone + resize vs reuse_audio_chunk.
    let source = vec![7i16; source_samples];
    let input: Vec<Vec<i16>> = (0..chunks).map(|_| source.clone()).collect();
    let baseline_audio = measure(runs, "audio baseline", || {
        audio_baseline(&input, target_samples)
    });
    let optimized_audio = measure(runs, "audio optimized", || {
        audio_optimized(&input, target_samples)
    });
    let old_allocs = baseline_audio[0].allocs;
    let new_allocs = optimized_audio[0].allocs;
    println!(
        "audio allocation reduction: {:.2}%",
        if old_allocs == 0 {
            0.0
        } else {
            100.0 * (1.0 - new_allocs as f64 / old_allocs as f64)
        }
    );

    // 3. After-save retention under the shared account. The payload is one 64-byte frame +
    // 16 i16 samples per chunk (the same data as above), charged to ReplayMemory like the
    // live buffer's data. Drained data stays charged while the save job owns the drain and
    // is released when the drain is dropped (ReplayDrain::drop in src/replay.rs).
    let frame_payload = 64usize;
    let audio_payload = 16 * std::mem::size_of::<i16>();
    let payload = chunks * (frame_payload + audio_payload);
    let memory = ReplayMemory::new(payload.max(4 * 1024 * 1024));
    let reserved = memory.try_reserve(payload);
    let while_held = memory.accounted();
    memory.release(payload);
    let after_release = memory.accounted();
    println!(
        "after-save retention: payload={payload} bytes reserved={reserved} charged_while_save_job_holds_drain={while_held} charged_after_release={after_release} budget={} bytes",
        memory.budget()
    );
    let _ = Arc::strong_count(&memory);
    println!("Note: this isolates allocation churn and accounting; it does not measure process RSS or end-to-end capture memory.");
}
