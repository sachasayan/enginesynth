//! Offline scene playback, microphone stems, monitoring mix and telemetry.
use crate::spec_with_overrides;
use engsim::audio::{self, AcousticMix, Decim, Level, RATE};
use engsim::engine::{Drive, Limiter, Mode, System};
use engsim::{telemetry, try_quality};
use serde::Deserialize;
use std::f64::consts::PI;
use std::io::{BufWriter, Write};
use std::path::Path;

#[derive(Deserialize)]
struct DriveCfg {
    mass: f64,
    wheel_r: f64,
    final_drive: f64,
    gears: Vec<f64>,
    shift_rpm: f64,
    shift_time: f64,
    #[serde(default)]
    start_gear: usize,
    #[serde(default = "default_cda")]
    cda: f64,
}
fn default_cda() -> f64 {
    0.7
}

#[derive(Deserialize)]
struct Scene {
    engine: String,
    #[serde(default)]
    mode: String,
    duration: f64,
    #[serde(default = "default_warmup")]
    warmup: f64,
    #[serde(default)]
    quality: String,
    start_rpm: Option<f64>,
    /// [time, throttle 0..1] keys, linear between
    throttle: Vec<[f64; 2]>,
    /// [time, rpm] keys for dyno mode
    #[serde(default)]
    rpm: Vec<[f64; 2]>,
    drive: Option<DriveCfg>,
    #[serde(default = "default_tele_rate")]
    tele_rate: f64,
    #[serde(default)]
    tele_t0: f64,
    tele_t1: Option<f64>,
    #[serde(default = "default_spm")]
    tele_spm: f64,
    /// "realtime" (a snapshot every 1/tele_rate s) or "strobe" (each frame steps the crank
    /// phase by a few degrees, taken from the most recent moment the engine was at that phase)
    #[serde(default)]
    tele_mode: String,
    /// strobe phase step per frame in crank degrees: [at zero rpm, at redline]
    #[serde(default = "default_strobe")]
    strobe_deg: [f64; 2],
    #[serde(default)]
    overrides: serde_json::Value,
    #[serde(default = "default_seed")]
    seed: u64,
    #[serde(default = "default_one")]
    mix_exhaust: f64,
    #[serde(default = "default_one")]
    mix_intake: f64,
    #[serde(default = "default_one")]
    mix_block: f64,
    /// 0 = no level compression, 0.5 = halve the dynamic range in dB
    #[serde(default = "default_compress")]
    compress: f64,
    /// fuel-air equivalence ratio (default 1.0)
    #[serde(default = "default_one")]
    phi: f64,
    /// share of overrun cycles that are fueled, 0..1 (default 0)
    #[serde(default)]
    overrun_fuel: f64,
    /// "fuel" (default) or "spark"
    #[serde(default)]
    limiter: String,
    /// lift-off pops, 0..1 (default 0)
    #[serde(default)]
    liftoff_pops: f64,
}
fn default_warmup() -> f64 {
    0.8
}
fn default_tele_rate() -> f64 {
    60.0
}
fn default_strobe() -> [f64; 2] {
    [9.0, 26.0]
}
fn default_spm() -> f64 {
    40.0
}
fn default_seed() -> u64 {
    0x9E3779B97F4A7C15
}
fn default_compress() -> f64 {
    0.30
}
fn default_one() -> f64 {
    1.0
}

fn interp(keys: &[[f64; 2]], t: f64) -> f64 {
    if keys.is_empty() {
        return 0.0;
    }
    if t <= keys[0][0] {
        return keys[0][1];
    }
    for w in keys.windows(2) {
        if t < w[1][0] {
            let f = (t - w[0][0]) / (w[1][0] - w[0][0]).max(1e-9);
            return w[0][1] + f * (w[1][1] - w[0][1]);
        }
    }
    keys[keys.len() - 1][1]
}

impl Scene {
    fn validate(&self, rate: f64) -> Result<usize, &'static str> {
        let frames = (self.duration * RATE as f64).round();
        // The largest WAV is stereo f32. Check before simulating or creating files.
        if frames < 1.0 || frames > ((u32::MAX - 36) / 8) as f64 {
            return Err("duration must fit at least one frame and a 32-bit RIFF header");
        }
        if rate < RATE as f64 || rate % RATE as f64 != 0.0 {
            return Err("the simulation rate must be an integer multiple of 48000 Hz");
        }
        if self.warmup < 0.0 || self.start_rpm.is_some_and(|r| r <= 0.0) {
            return Err("warmup must be nonnegative and start_rpm positive");
        }
        if !matches!(self.mode.as_str(), "" | "free" | "dyno" | "drive") {
            return Err("mode must be free, dyno or drive");
        }
        if !matches!(self.tele_mode.as_str(), "" | "strobe" | "realtime")
            || self.tele_rate <= 0.0
            || self.tele_rate > rate
            || self.tele_t0 < 0.0
            || self.tele_t1.unwrap_or(self.duration) < self.tele_t0
        {
            return Err("invalid telemetry mode, rate or time range");
        }
        if self.mode == "drive" {
            let d = self.drive.as_ref().ok_or("drive mode needs a drive block")?;
            if d.start_gear >= d.gears.len()
                || d.gears.iter().any(|g| *g <= 0.0)
                || d.final_drive <= 0.0
                || d.mass <= 0.0
                || d.wheel_r <= 0.0
                || d.shift_rpm <= 0.0
                || d.shift_time <= 0.0
            {
                return Err("invalid drive parameters or starting gear");
            }
        }
        if self.rpm.iter().any(|k| k[1] <= 0.0)
            || self.throttle.iter().any(|k| !(0.0..=1.0).contains(&k[1]))
            || [&self.rpm, &self.throttle].iter().any(|keys| keys.windows(2).any(|w| w[0][0] > w[1][0]))
        {
            return Err("keys must be time-ordered with positive rpm and throttle in 0..1");
        }
        Ok(frames as usize)
    }

    fn stereo(&self, [l, r, intake, block]: [f32; 4]) -> [f32; 2] {
        let centre = 0.707 * (self.mix_intake as f32 * intake + self.mix_block as f32 * block);
        [self.mix_exhaust as f32 * l + centre, self.mix_exhaust as f32 * r + centre]
    }
}

fn decimate(filters: &mut [Decim; 4], input: [f64; 4]) -> Option<[f32; 4]> {
    // Always advance all four filters, even when no output is due.
    let [l, r, intake, block] = std::array::from_fn(|i| filters[i].push(input[i]));
    Some([l? as f32, r? as f32, intake? as f32, block? as f32])
}

/// Estimate reconstruction peaks at quarter-sample intervals. A windowed
/// sinc per fractional phase avoids allocating a 4x copy of the track.
fn intersample_peak(mix: &[f32]) -> f32 {
    const HALF: usize = 16;
    let mut taps = [[0.0_f32; 2 * HALF]; 3];
    for (phase, row) in taps.iter_mut().enumerate() {
        for (i, h) in row.iter_mut().enumerate() {
            let a = PI * (i as f64 + 1.0 - HALF as f64 - (phase + 1) as f64 / 4.0);
            let w = a / HALF as f64;
            *h = (a.sin() / a * (0.42 + 0.5 * w.cos() + 0.08 * (2.0 * w).cos())) as f32;
        }
        let sum = row.iter().sum::<f32>();
        for h in row {
            *h /= sum;
        }
    }
    let mut peak = 0.0_f32;
    let mut channel = vec![0.0_f32; mix.len() / 2 + 2 * (HALF - 1)];
    for c in 0..2 {
        for (out, frame) in channel[HALF - 1..].iter_mut().zip(mix.chunks_exact(2)) {
            *out = frame[c];
        }
        for samples in channel.windows(2 * HALF) {
            for row in &taps {
                let y = samples.iter().zip(row).map(|(s, h)| s * h).sum::<f32>();
                peak = peak.max(y.abs());
            }
        }
    }
    peak
}

/// Linked compression and peak normalization. The order statistic is all we
/// need in both passes. Reuse its scratch space for the second pass.
fn master(mix: &mut [f32], compress: f64, mut level: Level) -> f32 {
    let n = mix.len() / 2;
    let mut scratch = Vec::with_capacity(mix.len());
    if compress > 0.0 {
        // Replay the follower from the same warm state after measuring its
        // reference. No need to keep another full-size envelope around.
        let mut probe = level.clone();
        scratch.extend(mix.chunks_exact(2).map(|s| probe.rms(s[0] as f64, s[1] as f64)));
        let index = (n as f64 * 0.98) as usize;
        let top = scratch.select_nth_unstable_by(index, f64::total_cmp).1.max(1e-9);
        for s in mix.chunks_exact_mut(2) {
            let rms = level.rms(s[0] as f64, s[1] as f64);
            let gain = (rms.max(top * 0.01) / top).powf(-compress).min(20.0) as f32;
            s[0] *= gain;
            s[1] *= gain;
        }
        scratch.clear();
    }
    scratch.extend(mix.iter().map(|x| x.abs() as f64));
    let index = (mix.len() as f64 * 0.999) as usize;
    let reference = scratch.select_nth_unstable_by(index, f64::total_cmp).1.max(1e-9);
    drop(scratch);
    let gain = 0.7 / reference as f32;
    let mut peak = 0.0_f32;
    // Smooth the playback boundaries only. Preserve every pascal of the stems.
    let fade = (RATE as usize / 125).min(n / 2).max(1);
    for (i, s) in mix.chunks_exact_mut(2).enumerate() {
        let distance = i.min(n - 1 - i);
        let u = distance.min(fade) as f32 / fade as f32;
        let window = u * u * (3.0 - 2.0 * u);
        for x in s {
            *x = audio::soft_limit((*x * gain) as f64) as f32 * window;
            peak = peak.max(x.abs());
        }
    }
    // One stereo trim for the entire track. Leave 1.5 dB of sample headroom
    // and 1.2 dB at the estimated reconstruction peak, without gain pumping.
    let trim = (0.84 / peak.max(0.84)).min(0.87 / intersample_peak(mix).max(0.87));
    if trim < 1.0 {
        for x in mix {
            *x *= trim;
        }
    }
    gain
}

pub fn run(scene_path: &str, out_dir: &str) -> Result<(), Box<dyn std::error::Error>> {
    let text = std::fs::read_to_string(scene_path)?;
    let sc: Scene = serde_json::from_str(&text)?;
    let q = try_quality(&sc.quality).ok_or_else(|| format!("unknown quality {:?}", sc.quality))?;
    let n = sc.validate(q.rate)?;
    let k = (q.rate / RATE as f64) as usize;
    let s = spec_with_overrides(&sc.engine, &sc.overrides);
    let out = Path::new(out_dir);
    let mut sys = System::build(&s, &q, sc.seed);
    sys.phi = sc.phi.clamp(0.5, 2.0);
    sys.overrun_fuel = sc.overrun_fuel.clamp(0.0, 1.0);
    sys.liftoff = sc.liftoff_pops.clamp(0.0, 1.0);
    sys.limiter_kind = match sc.limiter.as_str() {
        "" | "fuel" => Limiter::FuelCut,
        "spark" => Limiter::SparkCut,
        _ => return Err("limiter must be fuel or spark".into()),
    };

    let start_rpm = sc.start_rpm.unwrap_or(if sc.rpm.is_empty() { s.idle } else { sc.rpm[0][1] });
    // warm-up: hold speed so the pipes fill with hot gas and the cycle settles
    sys.mode = Mode::Dyno;
    sys.omega = start_rpm * PI / 30.0;
    sys.throttle_cmd = interp(&sc.throttle, 0.0).max(0.06);
    let mut filters = std::array::from_fn(|_| Decim::new(k));
    let mut level = Level::default();
    let mut ac_mix = AcousticMix::default();
    // Use the last quarter-second of existing warmup for both the FIR history,
    // the spatial acoustic stage, and the linked RMS detector. End exactly on
    // a decimation boundary even if the requested warmup is not a whole number of output frames.
    let warmup = (sc.warmup * q.rate).round() as usize;
    let prime = (warmup / k).min(RATE as usize / 4) * k;
    for _ in 0..warmup - prime {
        sys.advance();
    }
    for _ in 0..prime {
        if let Some(frame) = decimate(&mut filters, sys.advance()) {
            let [l, r] = sc.stereo(frame);
            let [ml, mr] = ac_mix.process(l as f64, r as f64);
            level.rms(ml, mr);
        }
    }
    sys.mode = match sc.mode.as_str() {
        "dyno" => Mode::Dyno,
        "drive" => {
            let d = sc.drive.as_ref().ok_or("missing drive parameters")?;
            let g = d.gears[d.start_gear] * d.final_drive;
            Mode::Drive(Drive {
                mass: d.mass,
                wheel_r: d.wheel_r,
                final_drive: d.final_drive,
                gears: d.gears.clone(),
                shift_rpm: d.shift_rpm,
                shift_time: d.shift_time,
                gear: d.start_gear,
                v: sys.omega * d.wheel_r / g,
                shifting: 0.0,
                cda: d.cda,
                auto: true,
                down_rpm: 0.0,
                brake: 0.0,
                locked: true,
                clutch_nm_per_l: 130.0,
                clutch_gain: 1.5,
                clutch_span: 0.0,
                eta: 1.0,
                grip: f64::INFINITY,
                t_avg: 0.0,
                grip_hl: 0.0,
                mu: 0.0,
                tc: 1.0,
            })
        }
        _ => Mode::Free,
    };
    sys.t = 0.0;

    std::fs::create_dir_all(out)?;
    let samples = telemetry::sample_counts(&sys, sc.tele_spm);
    let tele_t1 = sc.tele_t1.unwrap_or(sc.duration);
    let mut tele = BufWriter::new(std::fs::File::create(out.join("telemetry.bin"))?);
    let mut frame = Vec::new();
    sys.snapshot(&samples, &mut frame);
    let mut frames = 0usize;
    let mut strobe = (sc.tele_mode == "strobe")
        .then(|| telemetry::Strobe::new(&sys, frame.len(), sc.tele_rate, sc.tele_t0, tele_t1, sc.strobe_deg));

    let mut exhaust = Vec::with_capacity(n * 2);
    let mut intake = Vec::with_capacity(n);
    let mut block = Vec::with_capacity(n);
    let mut mix = Vec::with_capacity(n * 2);
    let mut log = String::from("t,rpm,torque,throttle,gear,speed_kmh\n");
    let wall = std::time::Instant::now();
    let mut tq_acc = 0.0;
    let log_steps = q.rate as usize / 50;
    let mut log_state = (0.0, 0.0, 0, 0.0);
    for i in 0..n * k {
        let t = i as f64 / q.rate;
        sys.throttle_cmd = interp(&sc.throttle, t);
        if matches!(sys.mode, Mode::Dyno) && !sc.rpm.is_empty() {
            sys.omega = interp(&sc.rpm, t) * PI / 30.0;
        }
        let o = sys.advance();
        tq_acc += sys.torque;
        if let Some(stems) = decimate(&mut filters, o) {
            let raw_stereo = sc.stereo(stems);
            let [ml, mr] = ac_mix.process(raw_stereo[0] as f64, raw_stereo[1] as f64);
            let stereo = [ml as f32, mr as f32];
            if !stems.iter().chain(&stereo).all(|v| v.is_finite()) {
                return Err(format!("non-finite audio at {t:.6} s").into());
            }
            exhaust.extend_from_slice(&stems[..2]);
            intake.push(stems[2]);
            block.push(stems[3]);
            mix.extend_from_slice(&stereo);
        }
        let due = if let Some(strobe) = &mut strobe {
            strobe.step(&mut sys, &samples, t, &mut frame)
        } else if t >= sc.tele_t0 + frames as f64 / sc.tele_rate && t <= tele_t1 {
            frame.clear();
            sys.snapshot(&samples, &mut frame);
            true
        } else {
            false
        };
        if due {
            for v in &frame {
                tele.write_all(&v.to_le_bytes())?;
            }
            frames += 1;
        }
        // Average only the samples we actually simulated, including the last
        // partial window. The timestamp denotes the start of each 20 ms bin.
        let count = i % log_steps + 1;
        if count == 1 {
            let (gear, v) = match &sys.mode {
                Mode::Drive(d) => (d.gear + 1, d.v * 3.6),
                _ => (0, 0.0),
            };
            log_state = (sys.rpm(), sys.throttle_eff, gear, v);
        }
        if count == log_steps || i + 1 == n * k {
            let start = (i + 1 - count) as f64 / q.rate;
            let (rpm, throttle, gear, v) = log_state;
            log.push_str(&format!("{start:.3},{rpm:.0},{:.1},{throttle:.3},{gear},{v:.1}\n", tq_acc / count as f64));
            tq_acc = 0.0;
        }
    }
    tele.flush()?;
    let secs = wall.elapsed().as_secs_f64();
    let g = master(&mut mix, sc.compress, level);
    audio::write_wav_f32(&out.join("stem_exhaust.wav"), 2, RATE, &exhaust)?;
    audio::write_wav_f32(&out.join("stem_intake.wav"), 1, RATE, &intake)?;
    audio::write_wav_f32(&out.join("stem_block.wav"), 1, RATE, &block)?;
    audio::write_wav16(&out.join("mix.wav"), 2, RATE, &mix)?;
    std::fs::write(out.join("log.csv"), log)?;

    let mut header = telemetry::header(&sys, &samples, frame.len(), q.rate);
    let scene_fields = serde_json::json!({
        "rate": sc.tele_rate, "t0": sc.tele_t0, "frames": frames, "duration": n as f64 / RATE as f64,
        "mode": if strobe.is_some() { "strobe" } else { "realtime" }, "strobe_deg": sc.strobe_deg,
        "phi": sys.phi, "overrun_fuel": sys.overrun_fuel, "liftoff_pops": sys.liftoff,
        "limiter": if sys.limiter_kind == Limiter::SparkCut { "spark" } else { "fuel" },
    });
    for (key, value) in scene_fields.as_object().unwrap() {
        header[key] = value.clone();
    }
    std::fs::write(out.join("telemetry.json"), serde_json::to_vec(&header)?)?;

    let rms = |v: &[f32]| (v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
    let db = |p: f64| 20.0 * (p / 2e-5).max(1e-12).log10();
    println!(
        "{}: {:.1} s of audio in {:.1} s ({:.1}x real time), {} telemetry frames, max substeps {}",
        s.name,
        sc.duration,
        secs,
        secs / sc.duration,
        frames,
        sys.max_sub
    );
    println!(
        "  stem level at 1 m: exhaust {:.0} dB SPL, intake {:.0} dB, block {:.0} dB; mix gain {:.3}",
        db(rms(&exhaust)),
        db(rms(&intake)),
        db(rms(&block)),
        g
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconstruction_peak_between_samples_on_either_channel() {
        // A 12 kHz sine starting at 45 degrees peaks between samples.
        for channel in [0, 1] {
            let mut mix = vec![0.0; 512];
            for (i, frame) in mix.chunks_exact_mut(2).enumerate() {
                let edge = i.min(255 - i).min(64) as f64;
                frame[channel] = ((0.5 - 0.5 * (PI * edge / 64.0).cos()) * (PI * (0.25 + 0.5 * i as f64)).sin()) as f32;
            }
            assert!(mix.iter().all(|s| s.abs() < 0.71));
            assert!((intersample_peak(&mix) - 1.0).abs() < 0.001);
        }
    }

    #[test]
    fn trim_preserves_silence_and_catches_short_bursts() {
        let mut mix = vec![0.0; 96_000];
        master(&mut mix, 0.5, Level::default());
        assert!(mix.iter().all(|s| *s == 0.0));
        for (i, frame) in mix[4000..4064].chunks_exact_mut(2).enumerate() {
            frame[1] = if i % 4 < 2 { 1.0 } else { -1.0 };
        }
        master(&mut mix, 0.0, Level::default());
        let peak = intersample_peak(&mix);
        assert!((0.869..=0.871).contains(&peak));
        assert!(mix.chunks_exact(2).all(|s| s[0] == 0.0));
    }
}
