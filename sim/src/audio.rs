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
