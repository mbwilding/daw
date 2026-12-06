//! NAM models against NAM Core's own renderer (`tools/render.cpp`, 64-frame blocks). The
//! fixtures in `tests/nam` are its output for `input.f32`; `cases.txt` lists each model, the
//! slim value it ran at (or `-`) and its reference.

use daw_dsp::nam::Model;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

struct Counting;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if WATCHING.with(Cell::get) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(l) }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn watched(f: impl FnOnce()) -> usize {
    let before = ALLOCS.load(Ordering::Relaxed);
    WATCHING.with(|w| w.set(true));
    f();
    WATCHING.with(|w| w.set(false));
    ALLOCS.load(Ordering::Relaxed) - before
}

fn floats(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

fn render(model: &Path, slim: Option<f32>, input: &[f32], block: usize) -> Vec<f32> {
    let mut m = Model::parse(&std::fs::read_to_string(model).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", model.display()));
    if let Some(s) = slim {
        m.set_slim(s);
    }
    m.prepare(block);
    let mut out = vec![0.0; input.len()];
    for (i, o) in input.chunks(block).zip(out.chunks_mut(block)) {
        m.process(&[i], o);
    }
    out
}

fn worst(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

/// Each line of `cases` is `name model slim`, the reference being `<name><suffix>`.
fn check(dir: &Path, cases: &str, input: &[f32], suffix: &str) {
    let mut failed = Vec::new();
    for line in cases.lines().filter(|l| !l.trim().is_empty()) {
        let [name, model, slim] = line.split_whitespace().collect::<Vec<_>>()[..] else { panic!("bad case: {line}") };
        let model = dir.join("models").join(model);
        if !model.exists() {
            continue;
        }
        let slim = (slim != "-").then(|| slim.parse().unwrap());
        let want = floats(&dir.join("ref").join(format!("{name}{suffix}")));
        let got = render(&model, slim, input, 64);
        let err = worst(&got, &want);
        let peak = want.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        println!("{name:32} max error {err:.2e} (peak {peak:.3})");
        if err > 1e-4 || err.is_nan() {
            failed.push(name.to_owned());
        }
    }
    assert!(failed.is_empty(), "too far from NAM: {failed:?}");
}

#[test]
fn matches_nam_core() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/nam");
    check(&dir, &std::fs::read_to_string(dir.join("cases.txt")).unwrap(), &floats(&dir.join("input.f32")), ".f32");
}

#[test]
fn block_size_and_reset_dont_change_the_sound() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/nam");
    let input = floats(&dir.join("input.f32"));
    let model = dir.join("models/wavenet_a2_feature_test.nam");
    let a = render(&model, None, &input, 64);
    let b = render(&model, None, &input, 37);
    assert!(worst(&a, &b) < 1e-5);
    let mut m = Model::parse(&std::fs::read_to_string(&model).unwrap()).unwrap();
    m.prepare(64);
    let mut out = vec![0.0; input.len()];
    m.process(&[&input], &mut out);
    m.reset();
    m.process(&[&input], &mut out);
    assert!(worst(&a, &out) < 1e-5);
}

#[test]
fn process_reset_and_slim_never_allocate() {
    fn send<T: Send>() {}
    send::<Model>();
    assert!(watched(|| drop(std::hint::black_box(vec![0u8; 8]))) > 0);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/nam");
    let input = floats(&dir.join("input.f32"));
    for line in std::fs::read_to_string(dir.join("cases.txt")).unwrap().lines() {
        let file = line.split_whitespace().nth(1).unwrap();
        let mut m = Model::parse(&std::fs::read_to_string(dir.join("models").join(file)).unwrap()).unwrap();
        m.prepare(64);
        let mut out = vec![0.0; input.len()];
        let n = watched(|| {
            m.process(&[&input], &mut out);
            m.reset();
            m.set_slim(0.1);
            m.process(&[&input[..100]], &mut out[..100]);
            m.set_slim(1.0);
            m.process(&[&input[..100]], &mut out[..100]);
        });
        assert_eq!(n, 0, "{file} allocated");
    }
}

#[test]
fn reads_metadata_and_rejects_bad_files() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/nam");
    let m = Model::parse(&std::fs::read_to_string(dir.join("models/lstm.nam")).unwrap()).unwrap();
    assert_eq!(m.sample_rate(), Some(48000.0));
    assert_eq!(m.inputs(), 1);
    assert_eq!(m.loudness(), Some(-37.840_687));
    assert_eq!(m.metadata().input_level_dbu, Some(18.3));
    assert!(!m.slimmable());
    assert!(Model::parse("{}").is_err());
    assert!(Model::parse(r#"{"version":"0.8.0","architecture":"LSTM","config":{},"weights":[]}"#).is_err());
    assert!(Model::parse(r#"{"version":"0.5.4","architecture":"LSTM","config":{"num_layers":1,"input_size":1,"hidden_size":1},"weights":[0]}"#).is_err());
}

/// Every model in `$NAM_WORK/manifest.txt` against `$NAM_WORK/ref/<name>.input.f32`.
#[test]
#[ignore = "needs NAM_WORK"]
fn matches_nam_core_full_length() {
    let Some(dir) = std::env::var_os("NAM_WORK") else { return };
    let dir = Path::new(&dir);
    check(dir, &std::fs::read_to_string(dir.join("manifest.txt")).unwrap(), &floats(&dir.join("input.f32")), ".input.f32");
}

/// Release-mode cost of `$NAM_WORK/models/<model>` per slim value as a fraction of real time.
#[test]
#[ignore = "needs NAM_WORK"]
fn cost() {
    let Some(dir) = std::env::var_os("NAM_WORK") else { return };
    let dir = Path::new(&dir);
    let input = floats(&dir.join("input.f32"));
    for (name, slim) in [("wavenet_a1_standard.nam", None), ("A2.nam", None), ("A2.nam", Some(0.3)), ("lstm.nam", None), ("linear_long.nam", None)] {
        for block in [64, 128] {
            let mut m = Model::parse(&std::fs::read_to_string(dir.join("models").join(name)).unwrap()).unwrap();
            if let Some(s) = slim {
                m.set_slim(s);
            }
            m.prepare(block);
            let mut out = vec![0.0; input.len()];
            let mut best = f64::MAX;
            for _ in 0..5 {
                let t = Instant::now();
                for (i, o) in input.chunks(block).zip(out.chunks_mut(block)) {
                    m.process(&[i], o);
                }
                best = best.min(t.elapsed().as_secs_f64());
            }
            println!("{name:28} slim {slim:?} block {block:3}: {:.2}% of real time", 100.0 * best / (input.len() as f64 / 48000.0));
        }
    }
}
