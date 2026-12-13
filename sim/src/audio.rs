//! Decimation from the simulation rate to 48 kHz, and WAV output.

use std::io::Write;

pub const RATE: u32 = 48_000;

/// Stereo-linked power follower shared by the live and offline level controls.
#[derive(Clone)]
pub struct Level {
    power: f64,
    attack: f64,
    release: f64,
}

impl Default for Level {
    fn default() -> Self {
        let alpha = |tau: f64| 1.0 - (-1.0 / (tau * RATE as f64)).exp();
        Self { power: 0.0, attack: alpha(0.010), release: alpha(0.250) }
    }
}

impl Level {
    #[inline]
    pub fn rms(&mut self, l: f64, r: f64) -> f64 {
        let e = 0.5 * (l * l + r * r);
        let alpha = if e > self.power { self.attack } else { self.release };
        self.power += (e - self.power) * alpha;
        self.power.sqrt()
    }
}

/// Second-order biquad filter (transposed direct form II) at 48 kHz.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn low_shelf(fc: f64, db: f64, q: f64, fs: f64) -> Self {
        let a = 10f64.powf(db / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * fc / fs;
        let (s, c) = w0.sin_cos();
        let alpha = s / (2.0 * q);
        let two_sa = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) + (a - 1.0) * c + two_sa;
        Self {
            b0: a * ((a + 1.0) - (a - 1.0) * c + two_sa) / a0,
            b1: 2.0 * a * ((a - 1.0) - (a + 1.0) * c) / a0,
            b2: a * ((a + 1.0) - (a - 1.0) * c - two_sa) / a0,
            a1: -2.0 * ((a - 1.0) + (a + 1.0) * c) / a0,
            a2: ((a + 1.0) + (a - 1.0) * c - two_sa) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn high_shelf(fc: f64, db: f64, q: f64, fs: f64) -> Self {
        let a = 10f64.powf(db / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * fc / fs;
        let (s, c) = w0.sin_cos();
        let alpha = s / (2.0 * q);
        let two_sa = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) - (a - 1.0) * c + two_sa;
        Self {
            b0: a * ((a + 1.0) + (a - 1.0) * c + two_sa) / a0,
            b1: -2.0 * a * ((a - 1.0) + (a + 1.0) * c) / a0,
            b2: a * ((a + 1.0) + (a - 1.0) * c - two_sa) / a0,
            a1: 2.0 * ((a - 1.0) - (a + 1.0) * c) / a0,
            a2: ((a + 1.0) - (a - 1.0) * c - two_sa) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn peaking(fc: f64, db: f64, q: f64, fs: f64) -> Self {
        let a = 10f64.powf(db / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * fc / fs;
        let (s, c) = w0.sin_cos();
        let alpha = s / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * c) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * c) / a0,
            a2: (1.0 - alpha / a) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

const FDN_MAX: usize = 1024;
const FDN_D: [usize; 4] = [149, 271, 439, 659]; // mutually prime: 3.1, 5.6, 9.1, 13.7 ms @ 48 kHz

/// Transparent asymmetric peak limiter: stays linear below the knee to preserve real
/// engine transient crest factor, then softly rounds peaks with slight positive-crest
/// asymmetry (even+odd warmth instead of symmetric odd-harmonic tanh buzz).
#[inline]
pub fn soft_limit(x: f64) -> f64 {
    let knee = if x >= 0.0 { 0.74 } else { 0.68 };
    let ceil = 0.98;
    let ax = x.abs();
    if ax <= knee {
        x
    } else {
        let span = ceil - knee;
        let over = (ax - knee) / span;
        let shaped = knee + span * over.tanh();
        if x >= 0.0 { shaped } else { -shaped }
    }
}

/// Listening-environment acoustic stage shared by live playback and offline mixes
/// (runs at 48 kHz; raw stems remain untouched physical pascals).
/// Models half-space ground bass loading, gentle off-axis balance, and a 4-channel
/// Hadamard FDN short outdoor/dyno early-reflection diffuser for natural 3D depth
/// and stereo decorrelation without comb-filter ringing.
#[derive(Clone)]
pub struct AcousticMix {
    low: [Biquad; 2],
    mid: [Biquad; 2],
    high: [Biquad; 2],
    fdn_buf: [[f64; FDN_MAX]; 4],
    fdn_pos: [usize; 4],
    fdn_lp: [f64; 4],
    fdn_a: f64,
}

impl Default for AcousticMix {
    fn default() -> Self {
        let fs = RATE as f64;
        Self {
            low: [Biquad::low_shelf(135.0, 2.2, 0.707, fs); 2],
            mid: [Biquad::peaking(780.0, -1.8, 0.85, fs); 2],
            high: [Biquad::high_shelf(10_000.0, -0.8, 0.707, fs); 2],
            fdn_buf: [[0.0; FDN_MAX]; 4],
            fdn_pos: [0; 4],
            fdn_lp: [0.0; 4],
            fdn_a: 1.0 - (-2.0 * std::f64::consts::PI * 2600.0 / fs).exp(),
        }
    }
}

impl AcousticMix {
    #[inline]
    pub fn process(&mut self, l: f64, r: f64) -> [f64; 2] {
        let mask = FDN_MAX - 1;
        let mut d = [0.0; 4];
        for i in 0..4 {
            let rpos = self.fdn_pos[i].wrapping_sub(FDN_D[i]) & mask;
            let raw = self.fdn_buf[i][rpos];
            // Air & ground high-frequency damping inside the reflection loop
            self.fdn_lp[i] += self.fdn_a * (raw - self.fdn_lp[i]);
            d[i] = self.fdn_lp[i];
        }
        // Orthonormal 4x4 Hadamard feedback mixing (RT60 ~ 48 ms, zero metallic ringing)
        let fb = 0.40 * 0.5;
        let h0 = fb * (d[0] + d[1] + d[2] + d[3]);
        let h1 = fb * (d[0] - d[1] + d[2] - d[3]);
        let h2 = fb * (d[0] + d[1] - d[2] - d[3]);
        let h3 = fb * (d[0] - d[1] - d[2] + d[3]);
        let m = 0.5 * (l + r);
        let s = 0.5 * (l - r);
        let ins = [l + h0, r + h1, m + 0.5 * s + h2, m - 0.5 * s + h3];
        for i in 0..4 {
            self.fdn_buf[i][self.fdn_pos[i]] = ins[i];
            self.fdn_pos[i] = (self.fdn_pos[i] + 1) & mask;
        }
        // Decorrelated stereo early reflections (even single-tailpipe cars gain natural width)
        let wet_l = 0.125 * (d[0] + 0.72 * d[2] + 0.35 * d[3]);
        let wet_r = 0.125 * (d[1] - 0.72 * d[3] + 0.35 * d[2]);
        let wl = l + wet_l;
        let wr = r + wet_r;
        let yl = self.high[0].run(self.mid[0].run(self.low[0].run(wl)));
        let yr = self.high[1].run(self.mid[1].run(self.low[1].run(wr)));
        [yl, yr]
    }
}

pub struct Decim {
    taps: Vec<f64>,
    buf: Vec<f64>,
    pos: usize,
    k: usize,
    phase: usize,
}

impl Decim {
    pub fn new(k: usize) -> Self {
        assert!(k > 0);
        let m = 24 * k;
        let n = 2 * m + 1;
        let fc = 0.45 / k as f64; // cycles per input sample
        let mut taps = vec![0.0; n];
        let mut sum = 0.0;
        for i in 0..n {
            let x = i as f64 - m as f64;
            let sinc = if x == 0.0 {
                2.0 * fc
            } else {
                (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x)
            };
            let w = 0.42 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos()
                + 0.08 * (4.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos();
            taps[i] = sinc * w;
            sum += taps[i];
        }
        for t in taps.iter_mut() {
            *t /= sum;
        }
        Decim { taps, buf: vec![0.0; n], pos: 0, k, phase: 0 }
    }

    #[inline]
    pub fn push(&mut self, x: f64) -> Option<f64> {
        let n = self.buf.len();
        self.buf[self.pos] = x;
        self.pos += 1;
        if self.pos == n {
            self.pos = 0;
        }
        self.phase += 1;
        if self.phase < self.k {
            return None;
        }
        self.phase = 0;
        let mut acc = 0.0;
        let (a, b) = self.buf.split_at(self.pos);
        let (first, last) = self.taps.split_at(b.len());
        for (v, tap) in b.iter().zip(first) {
            acc += v * tap;
        }
        for (v, tap) in a.iter().zip(last) {
            acc += v * tap;
        }
        Some(acc)
    }
}

fn header(w: &mut impl Write, channels: u16, rate: u32, bits: u16, float: bool, frames: usize) -> std::io::Result<()> {
    let block = channels * bits / 8;
    let data = (frames * block as usize) as u32;
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&(if float { 3u16 } else { 1u16 }).to_le_bytes())?;
    w.write_all(&channels.to_le_bytes())?;
    w.write_all(&rate.to_le_bytes())?;
    w.write_all(&(rate * block as u32).to_le_bytes())?;
    w.write_all(&block.to_le_bytes())?;
    w.write_all(&bits.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data.to_le_bytes())?;
    Ok(())
}

/// Interleaved 16-bit PCM.
pub fn write_wav16(path: &std::path::Path, channels: u16, rate: u32, data: &[f32]) -> std::io::Result<()> {
    let mut w = std::io::BufWriter::new(std::fs::File::create(path)?);
    header(&mut w, channels, rate, 16, false, data.len() / channels as usize)?;
    for &s in data {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        w.write_all(&v.to_le_bytes())?;
    }
    w.flush()
}

/// Interleaved 32-bit float (pascals at the microphone, for the stems).
pub fn write_wav_f32(path: &std::path::Path, channels: u16, rate: u32, data: &[f32]) -> std::io::Result<()> {
    let mut w = std::io::BufWriter::new(std::fs::File::create(path)?);
    header(&mut w, channels, rate, 32, true, data.len() / channels as usize)?;
    for &s in data {
        w.write_all(&s.to_le_bytes())?;
    }
    w.flush()
}
