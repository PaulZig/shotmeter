//! Simulated-shot tests for the detector, ported from test/dsp_test.cpp.
use shotmeter::dsp::*;

fn to_s(frac: f64) -> i32 {
    (frac * 2_147_483_648.0).clamp(-2_147_483_648.0, 2_147_483_647.0) as i32
}

/// Friedlander blast: peak `p` (fraction), positive phase `td` seconds, starting at sample `t0`.
fn blast(t: i64, t0: i64, p: f64, td: f64) -> f64 {
    if t < t0 {
        return 0.0;
    }
    let x = (t - t0) as f64 / FS as f64;
    p * (1.0 - x / td) * (-x / td * 1.5).exp()
}

/// Small deterministic noise, about +-1e-6 of full scale.
struct Noise(u32);
impl Noise {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f64 / (1u32 << 24) as f64 * 2e-6 - 1e-6
    }
}

struct Rig {
    det: Detector,
    free: Vec<Capture>,
    done: Vec<(Capture, i64)>, // capture and the sample index it finished on
    missed: u32,
    t: i64,
    recycle: bool,
}

impl Rig {
    fn new(bufs: usize, th_db: f32) -> Self {
        let mut det = Detector::new();
        det.threshold = from_db(th_db);
        Rig { det, free: (0..bufs).map(|_| Capture::new()).collect(), done: vec![], missed: 0, t: 0, recycle: true }
    }
    fn run(&mut self, n: i64, mut f: impl FnMut(i64) -> f64) {
        for _ in 0..n {
            let mut spare = self.free.pop();
            let fed = self.det.feed(to_s(f(self.t)), &mut spare);
            if let Some(s) = spare {
                self.free.push(s);
            }
            if fed.missed {
                self.missed += 1;
            }
            if let Some(c) = fed.done {
                if self.recycle {
                    let copy = Capture { pcm: c.pcm.clone(), peak: c.peak, raw_peak: c.raw_peak };
                    self.done.push((copy, self.t));
                    self.free.push(c);
                } else {
                    self.done.push((c, self.t));
                }
            }
            self.t += 1;
        }
    }
}

#[test]
fn db_scaling() {
    for db in [90.0f32, 110.0, 128.0] {
        assert!((to_db(from_db(db)) - db).abs() < 0.01, "round trip {db}");
    }
    assert!((to_db(0.5) - 132.5).abs() < 0.3, "clip point {}", to_db(0.5));
}

#[test]
fn lowpass_response() {
    for (f, want) in [(1000.0, 0.0), (5000.0, 0.0), (10_000.0, 0.0), (20_000.0, -3.01)] {
        let mut lp = Lowpass20k::default();
        let mut mx = 0f64;
        for i in 0..FS / 10 {
            let x = 0.1 * (2.0 * std::f64::consts::PI * f * i as f64 / FS as f64).sin();
            let y = lp.run(x as f32) as f64;
            if i > FS / 20 {
                mx = mx.max(y.abs());
            }
        }
        let g = 20.0 * (mx / 0.1).log10();
        assert!((g - want).abs() < 0.3, "gain {g:.2} dB at {f} Hz");
    }
}

#[test]
fn blast_120db() {
    let mut r = Rig::new(3, 110.0);
    let (t0, p) = (FS as i64 / 2, from_db(120.0) as f64);
    let mut n = Noise(1);
    r.run(FS as i64, |t| blast(t, t0, p, 0.002) + n.next());
    assert_eq!(r.done.len(), 1);
    let (c, end) = &r.done[0];
    let (db, raw) = (to_db(c.peak), to_db(c.raw_peak));
    assert!((raw - 120.0).abs() < 0.1, "raw {raw}");
    assert!((db - 120.0).abs() < 1.5, "filtered {db}");
    assert!(raw <= HOT_DB);
    // Onset sits at or just before the trigger sample, PRE.
    let first = c.pcm.iter().position(|&s| s.abs() > to_s(1e-4)).unwrap();
    assert!(first > PRE - 20 && first <= PRE, "onset at {first}");
    // Captured samples match the input stream, in order.
    let start = end - CAP as i64 + 1;
    let bad = (0..CAP)
        .filter(|&i| (c.pcm[i] as f64 / 2_147_483_648.0 - blast(start + i as i64, t0, p, 0.002)).abs() > 2e-6)
        .count();
    assert_eq!(bad, 0, "samples out of order");
}

#[test]
fn shots_closer_than_200ms_count_once() {
    for (gap, want) in [(0.1, 1), (0.19, 1), (0.21, 2), (0.25, 2)] {
        let mut r = Rig::new(3, 110.0);
        let p = from_db(120.0) as f64;
        let (a, b) = (FS as i64 / 4, FS as i64 / 4 + (gap * FS as f64) as i64);
        r.run(FS as i64, |t| blast(t, a, p, 0.002) + blast(t, b, p, 0.002));
        assert_eq!(r.done.len(), want, "gap {gap}");
    }
}

#[test]
fn below_threshold_ignored() {
    let mut r = Rig::new(3, 110.0);
    let mut n = Noise(2);
    r.run(FS as i64, |t| blast(t, FS as i64 / 2, from_db(105.0) as f64, 0.002) + n.next());
    assert!(r.done.is_empty());
}

#[test]
fn no_free_buffer_counts_missed() {
    let mut r = Rig::new(1, 110.0);
    r.recycle = false;
    let p = from_db(120.0) as f64;
    let q = FS as i64 / 4;
    r.run(FS as i64, |t| blast(t, q, p, 0.002) + blast(t, q + FS as i64 / 2, p, 0.002));
    assert_eq!(r.done.len(), 1);
    assert!(r.missed >= 1);
}

#[test]
fn hot_flagged() {
    let mut r = Rig::new(3, 110.0);
    r.run(FS as i64 / 2, |t| blast(t, FS as i64 / 4, from_db(130.0) as f64, 0.002));
    assert_eq!(r.done.len(), 1);
    assert!(to_db(r.done[0].0.raw_peak) > HOT_DB);
}

#[test]
fn no_trigger_before_ring_full() {
    let mut r = Rig::new(3, 110.0);
    r.run(FS as i64 / 2, |t| blast(t, 100, from_db(120.0) as f64, 0.002));
    assert!(r.done.is_empty());
}

/// Same numbers as the C++ detector printed, so the port can be compared.
#[test]
fn matches_cpp_reference() {
    let mut r = Rig::new(3, 110.0);
    let p = from_db(120.0) as f64;
    r.run(FS as i64, |t| blast(t, FS as i64 / 2, p, 0.002));
    let db = to_db(r.done[0].0.peak);
    assert!((db - 120.97).abs() < 0.02, "filtered {db:.2}, C++ gave 120.97");
}
