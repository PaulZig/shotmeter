//! Shot detection and peak measurement, ported from `ShotMeter/dsp.h`.

pub const FS: u32 = 96_000;
/// Samples kept before the trigger (20 ms).
pub const PRE: usize = 1920;
/// Samples kept after it (180 ms).
pub const POST: usize = 17_280;
pub const CAP: usize = PRE + POST;

/// Nominal scaling: PUI AOM-5035L-HD3-LW100-R is -35 dBV/Pa. Its output goes to the left ADC
/// input and its ground to the right, and each sample is (L - R) / 2. PCM1808 full scale is
/// 1.5 V peak per input, so sample full scale (3.0 V) is never reached: the left input
/// clips at half scale, about 132.5 dB peak.
pub const MIC_V_PER_PA: f32 = 0.0178;
pub const ADC_FS_VPEAK: f32 = 3.0;
/// The mic circuit on 5 V and the ADC both run out near 131-132 dB peak. Warn before that.
pub const HOT_DB: f32 = 128.0;

const FULL_SCALE: f32 = 2_147_483_648.0;

/// Fraction of ADC full scale to nominal dB SPL peak.
pub fn to_db(x: f32) -> f32 {
    let x = x.max(1e-7);
    20.0 * (x * ADC_FS_VPEAK / MIC_V_PER_PA / 20e-6).log10()
}

/// Nominal dB SPL peak to fraction of ADC full scale.
pub fn from_db(db: f32) -> f32 {
    10f32.powf(db / 20.0) * 20e-6 * MIC_V_PER_PA / ADC_FS_VPEAK
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    pub fn lowpass(fc: f32, q: f32) -> Self {
        let w = 2.0 * core::f32::consts::PI * fc / FS as f32;
        let (c, al) = (w.cos(), w.sin() / (2.0 * q));
        let a0 = 1.0 + al;
        let b0 = (1.0 - c) / 2.0 / a0;
        Biquad { b0, b1: (1.0 - c) / a0, b2: b0, a1: -2.0 * c / a0, a2: (1.0 - al) / a0, z1: 0.0, z2: 0.0 }
    }

    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// 4th-order Butterworth low-pass at 20 kHz, as two biquads.
#[derive(Clone, Copy, Debug)]
pub struct Lowpass20k(Biquad, Biquad);

impl Default for Lowpass20k {
    fn default() -> Self {
        Lowpass20k(Biquad::lowpass(20_000.0, 0.541_196_1), Biquad::lowpass(20_000.0, 1.306_563))
    }
}

impl Lowpass20k {
    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        self.1.run(self.0.run(x))
    }
}

/// One recorded shot. The buffer is reused: the firmware passes captures back and forth
/// between the sampler and the main task instead of allocating.
pub struct Capture {
    /// CAP samples, 24-bit data left-aligned in 32 bits, unfiltered.
    pub pcm: Vec<i32>,
    /// 20 kHz low-passed peak, fraction of full scale.
    pub peak: f32,
    /// Unfiltered peak, used for the overload warning.
    pub raw_peak: f32,
}

impl Capture {
    pub fn new() -> Self {
        Capture { pcm: vec![0; CAP], peak: 0.0, raw_peak: 0.0 }
    }

    /// Allocates without aborting when memory runs out.
    pub fn try_new() -> Option<Self> {
        let mut pcm = Vec::new();
        pcm.try_reserve_exact(CAP).ok()?;
        pcm.resize(CAP, 0);
        Some(Capture { pcm, peak: 0.0, raw_peak: 0.0 })
    }

    #[inline]
    fn track(&mut self, s: i32, y: f32) {
        let (r, a) = ((s as f32 / FULL_SCALE).abs(), y.abs());
        if a > self.peak {
            self.peak = a;
        }
        if r > self.raw_peak {
            self.raw_peak = r;
        }
    }
}

impl Default for Capture {
    fn default() -> Self {
        Self::new()
    }
}

/// What one call to [`Detector::feed`] produced.
#[derive(Default)]
pub struct Fed {
    /// A finished capture, to be handed on.
    pub done: Option<Capture>,
    /// The level crossed the threshold but no empty buffer was available.
    pub missed: bool,
}

pub struct Detector {
    lpf: Lowpass20k,
    ring: Vec<i32>,
    ring_f: Vec<f32>,
    rp: usize,
    warm: usize,
    n: usize,
    cur: Option<Capture>,
    /// Trigger level on the filtered signal, fraction of full scale.
    pub threshold: f32,
}

impl Default for Detector {
    fn default() -> Self {
        Self::new()
    }
}

impl Detector {
    pub fn new() -> Self {
        Detector {
            lpf: Lowpass20k::default(),
            ring: vec![0; PRE],
            ring_f: vec![0.0; PRE],
            rp: 0,
            warm: 0,
            n: 0,
            cur: None,
            threshold: 0.01,
        }
    }

    /// Feed one sample. `spare` holds an empty buffer, or `None` if none is free; the
    /// detector takes it when a shot starts.
    pub fn feed(&mut self, s: i32, spare: &mut Option<Capture>) -> Fed {
        let y = self.lpf.run(s as f32 / FULL_SCALE);
        let mut out = Fed::default();
        if let Some(c) = self.cur.as_mut() {
            c.pcm[self.n] = s;
            self.n += 1;
            c.track(s, y);
            if self.n == CAP {
                out.done = self.cur.take();
                self.warm = 0;
            }
        } else if self.warm >= PRE && y.abs() > self.threshold {
            if let Some(mut c) = spare.take() {
                c.peak = 0.0;
                c.raw_peak = 0.0;
                for i in 0..PRE {
                    let k = (self.rp + i) % PRE;
                    c.pcm[i] = self.ring[k];
                    c.track(self.ring[k], self.ring_f[k]);
                }
                c.pcm[PRE] = s;
                c.track(s, y);
                self.n = PRE + 1;
                self.cur = Some(c);
            } else {
                out.missed = true;
                self.warm = 0;
            }
        }
        self.ring[self.rp] = s;
        self.ring_f[self.rp] = y;
        self.rp = (self.rp + 1) % PRE;
        if self.warm < PRE {
            self.warm += 1;
        }
        out
    }
}
