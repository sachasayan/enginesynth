//! Real-time session: one engine, stepped a block at a time for an audio callback, with
//! stroboscopic telemetry frames for the picture. Exposed to WebAssembly through a C ABI.

use crate::audio::{soft_limit, AcousticMix, Decim, Level, RATE};
use crate::engine::*;
use crate::prof::{self, cat};
use crate::spec::{self, EngineSpec};
use crate::telemetry::{self, Strobe};
use std::f64::consts::PI;
use std::sync::OnceLock;

const FRAME_RATE: f64 = 60.0;
/// The browser uses 0 (light) and 1 (heavy). 5 and up are experiments:
/// `+f` f32 grid fluxes, `+m` cheaper cylinder maths, `+r` warm-started radiation solve.
// The two levels the page uses (0 light, 1 heavy) include `+m` and `+r` (about 11% less CPU,
// differences at rounding level). The plain names stay at 13 and 14.
const QUALITIES: [&str; 15] = ["live48+W+m+r", "live96+W+m+r", "live48", "live96", "live48+w", "live48+W+f", "live96+W+f", "live48+W+m", "live96+W+m", "live48+W+f+m", "live96+W+f+m", "live48+W+m+r", "live96+W+m+r", "live48+W", "live96+W"];

// A step at the throttle sends separate pressure fronts down the
// intake and exhaust. Catch brief overloads before the slower level
// follower responds. The simulation and its microphone taps stay raw.
#[derive(Default)]
struct ThrottleTransient {
    previous: f64,
    movement: f64,
    power: f64,
}

impl ThrottleTransient {
    fn gain(&mut self, l: f64, r: f64, throttle: f64) -> f64 {
        // Stereo-linked detector at 48 kHz, after decimation.
        let change = (throttle - self.previous).abs();
        self.previous = throttle;
        let decay = |seconds: f64| (-1. / (RATE as f64 * seconds)).exp();
        self.movement = (self.movement * decay(0.035) + change).min(1.);
        let power = (l * l + r * r) * 0.5;
        let tau = if power > self.power { 0.00055 } else { 0.016 };
        self.power += (power - self.power) * (1. - decay(tau));
        // Limit only the excess over -14 dBFS, leaving normal pulses alone.
        let limit = 0.20;
        if self.movement <= 0.05 || self.power <= limit * limit {
            return 1.;
        }
        let weight = ((self.movement - 0.05) / 0.22).min(1.);
        1. - weight * (1. - limit / self.power.sqrt())
    }
}

pub struct Live {
    sys: System,
    k: usize,
    rate: f64,
    dec: [Decim; 4],
    listener: crate::listener::Listener,
    samples: Vec<usize>,
    header: Vec<u8>,
    frame: Vec<f32>,
    frame_seq: u32,
    strobe: Strobe,
    inner: u64,
    transient: Option<ThrottleTransient>,
    throttle_target: f64,
    throttle_stage: f64,
    throttle_alpha: f64,
    env: Level,
    mix: AcousticMix,
    reference: f64,
    fade: f64,
}

impl Live {
    pub fn new(req: &serde_json::Value, quality_idx: usize, start_rpm: f64) -> Option<Live> {
        let name = req.get("engine")?.as_str()?;
        if !start_rpm.is_finite() {
            return None;
        }
        let s = spec::preset(name)?.with_overrides(&req["overrides"]).ok()?;
        let qname = QUALITIES[quality_idx % QUALITIES.len()];
        let q = crate::quality(qname);
        let k = (q.rate / RATE as f64).round() as usize;
        let mut sys = System::build(&s, &q, 0x9E3779B97F4A7C15);
        sys.mode = Mode::Free;
        if start_rpm > 0.0 {
            sys.omega = start_rpm * PI / 30.0;
        }
        let samples = telemetry::sample_counts(&sys, 40.0);
        let mut frame = Vec::new();
        sys.snapshot(&samples, &mut frame);
        let degrees = [9.0, 26.0];
        let strobe = Strobe::new(&sys, frame.len(), FRAME_RATE, 0.0, f64::INFINITY, degrees);
        let mut header = telemetry::header(&sys, &samples, frame.len(), q.rate);
        header["live"] = true.into();
        header["quality"] = qname.into();
        header["rate"] = FRAME_RATE.into();
        header["t0"] = 0.0.into();
        header["mode"] = "strobe".into();
        header["strobe_deg"] = serde_json::json!(degrees);
        if let Some(v) = vehicle_json(&s) {
            header["vehicle"] = v;
        }
        Some(Live {
            sys,
            k,
            rate: q.rate,
            dec: std::array::from_fn(|_| Decim::new(k)),
            listener: crate::listener::Listener::with_intake_duct(s.lfa_intake),
            samples,
            header: serde_json::to_vec(&header).ok()?,
            frame,
            frame_seq: 0,
            strobe,
            inner: 0,
            transient: (!s.itb && s.boost.is_none()).then(ThrottleTransient::default),
            throttle_target: 0.0,
            throttle_stage: 0.0,
            throttle_alpha: 1.0 - (-1.0 / (0.0015 * q.rate)).exp(),
            env: Level::default(),
            mix: AcousticMix::default(),
            reference: crate::listening_levels::reference(name),
            fade: 0.0,
        })
    }

    // The page sends discrete commands. Two cascaded 1.5 ms poles bring the
    // throttle to 97% in 8 ms without a step at either end. Advance at the
    // simulation rate, independent of callback size or command frequency.
    fn move_throttle(&mut self) {
        if self.sys.throttle_cmd == self.throttle_target && self.throttle_stage == self.throttle_target {
            return;
        }
        let a = self.throttle_alpha;
        self.throttle_stage += a * (self.throttle_target - self.throttle_stage);
        self.sys.throttle_cmd += a * (self.throttle_stage - self.sys.throttle_cmd);
        if (self.sys.throttle_cmd - self.throttle_target).abs() < 1e-9 && (self.throttle_stage - self.throttle_target).abs() < 1e-9 {
            self.sys.throttle_cmd = self.throttle_target;
            self.throttle_stage = self.throttle_target;
        }
    }

    /// Fill `out` (interleaved stereo, 48 kHz) with the next block.
    pub fn process(&mut self, out: &mut [f32]) {
        for fr in out.chunks_exact_mut(2) {
            let mut stems = [0.0; 4];
            for _ in 0..self.k {
                self.move_throttle();
                let o = self.sys.advance();
                self.inner += 1;
                let qt = prof::now();
                let t = self.inner as f64 / self.rate;
                if self.strobe.step(&mut self.sys, &self.samples, t, &mut self.frame) {
                    self.frame_seq = self.frame_seq.wrapping_add(1);
                }
                let qt = prof::lap(cat::STROBE, qt);
                for c in 0..4 {
                    if let Some(v) = self.dec[c].push(o[c]) {
                        stems[c] = v;
                    }
                }
                prof::lap(cat::DECIM, qt);
            }
            let qt = prof::now();
            let stereo = self.listener.process(stems);
            let [mut l, mut r] = self.mix.process(stereo[0], stereo[1]);
            if !(l.is_finite() && r.is_finite()) {
                l = 0.0;
                r = 0.0;
            }
            // Fixed stock reference preserves sustained load differences. The
            // attack-biased detector reads above RMS. Lift quiet passages
            // modestly and compress harder only for exceptional overshoots.
            let ratio = self.env.rms(l, r) / self.reference;
            let g = 0.14 / self.reference * ratio.clamp(0.04, 3.).powf(-0.22)
                * (3. / ratio.max(3.)).powf(0.75);
            let g = if let Some(transient) = &mut self.transient {
                g * transient.gain(l * g, r * g, self.sys.throttle_cmd)
            } else {
                g
            };
            self.fade = (self.fade + 1.0 / 2400.0).min(1.0);
            fr[0] = (soft_limit(l * g) * self.fade) as f32;
            fr[1] = (soft_limit(r * g) * self.fade) as f32;
            prof::lap(cat::OUTPUT, qt);
        }
    }

    fn set_drive(&mut self, on: bool) {
        if on {
            if matches!(self.sys.mode, Mode::Drive(_)) {
                return;
            }
            // the engine's own vehicle, or the generic car (engine.rs, Drive::for_engine), from rest
            let mut d = Drive::for_engine(&self.sys.spec, 0, 0.0);
            d.auto = true;
            d.locked = false;
            d.down_rpm = Drive::auto_down_rpm(&self.sys.spec);
            self.sys.mode = Mode::Drive(d);
        } else {
            self.sys.mode = Mode::Free;
        }
    }
}

/// What the app shows of the vehicle an engine pushes in Drive (docs/physics.md, "Vehicles in Drive"):
/// name, kind, mass with the driver or rider, gear count. None for the generic car.
pub fn vehicle_json(s: &EngineSpec) -> Option<serde_json::Value> {
    let v = s.vehicle.as_ref()?;
    let d = Drive::for_engine(s, 0, 0.0);
    Some(serde_json::json!({"name": v.name, "kind": v.kind, "mass_kg": d.mass, "gear_count": d.gears.len()}))
}

// ---------------------------------------------------------------- C ABI for WebAssembly

#[no_mangle]
pub extern "C" fn es_alloc(n: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(n.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `p` must come from `es_alloc(n)`.
#[no_mangle]
pub unsafe extern "C" fn es_free(p: *mut u8, n: usize) {
    drop(Vec::from_raw_parts(p, 0, n.max(1)));
}

fn presets() -> &'static [u8] {
    static PRESETS: OnceLock<Vec<u8>> = OnceLock::new();
    PRESETS.get_or_init(|| {
        let list: Vec<_> = spec::names()
            .iter()
            .map(|n| {
                let s = spec::preset(n).unwrap();
                let mut e = serde_json::json!({"name": s.name, "label": s.label, "cylinders": s.n(), "layout": s.layout, "redline": s.redline, "idle": s.idle, "itb": s.itb, "litres": s.disp() * 1000.0, "kind": s.kind, "units": s.units(), "chamber_cc": s.disp_cyl() * 1.0e6, "spec": s});
                // The Workshop edits overlap at the valve seat, independent of
                // the checking lift quoted on the original cam card.
                if s.cam.is_some() {
                    e["cam_seat"] = serde_json::json!(s.events(false));
                }
                if s.cam_high.is_some() {
                    e["cam_high_seat"] = serde_json::json!(s.events(true));
                }
                // the library's induction label, only on engines that came boosted from the factory
                if let Some(b) = &s.boost {
                    e["induction"] = serde_json::json!(b.induction);
                }
                // and the vehicle, only on engines whose definition has one
                if let Some(v) = vehicle_json(&s) {
                    e["vehicle"] = v;
                }
                e
            })
            .collect();
        serde_json::to_vec(&list).unwrap()
    })
}

#[no_mangle]
pub extern "C" fn es_presets_ptr() -> *const u8 {
    presets().as_ptr()
}
#[no_mangle]
pub extern "C" fn es_presets_len() -> usize {
    presets().len()
}

/// Create a session from a JSON request {"engine": name, "overrides": {...}}. Returns null on a bad request.
/// # Safety
/// `json` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn es_new(json: *const u8, len: usize, quality: u32, start_rpm: f64) -> *mut Live {
    let bytes = std::slice::from_raw_parts(json, len);
    let req: serde_json::Value = match serde_json::from_slice(bytes) {
        Ok(v) => v,
        Err(_) => return std::ptr::null_mut(),
    };
    match Live::new(&req, quality as usize, start_rpm) {
        Some(l) => Box::into_raw(Box::new(l)),
        None => std::ptr::null_mut(),
    }
}

/// # Safety
/// All functions below take a pointer returned by `es_new` that has not been freed.
#[no_mangle]
pub unsafe extern "C" fn es_drop(l: *mut Live) {
    if !l.is_null() {
        drop(Box::from_raw(l));
    }
}
#[no_mangle]
pub unsafe extern "C" fn es_header_ptr(l: *const Live) -> *const u8 {
    (*l).header.as_ptr()
}
#[no_mangle]
pub unsafe extern "C" fn es_header_len(l: *const Live) -> usize {
    (*l).header.len()
}
#[no_mangle]
pub unsafe extern "C" fn es_process(l: *mut Live, out: *mut f32, frames: usize) {
    (*l).process(std::slice::from_raw_parts_mut(out, frames * 2));
}

/// Offline bank capture. Keep es_process and the live mixer identical to playback.
#[no_mangle]
pub unsafe extern "C" fn es_bake_hold(l: *mut Live, rpm: f64) -> bool {
    let s = &mut (*l).sys;
    if !(s.spec.idle..=s.spec.redline).contains(&rpm) {
        return false;
    }
    s.mode = Mode::Dyno;
    s.omega = rpm * PI / 30.0;
    true
}

/// Finish a warmed, disposable dyno session with a throttle transition.
/// Return the intake (or just the vent microphone) and exhaust separately,
/// in pascals. No ongoing engine bed in the valve shot. Do not call
/// es_process again after filtering the microphone list.
/// # Safety
/// l must be a live session and out must hold 2 * frames writable floats.
#[no_mangle]
pub unsafe extern "C" fn es_bake_event(l: *mut Live, out: *mut f32, frames: usize, vent: bool) {
    let live = &mut *l;
    if vent {
        live.sys.sources.retain(|s| s.stem == 0 || s.jet);
        live.sys.set_whistle(0.0);
        for t in &mut live.sys.turbos {
            t.wh_q = 0.0;
            t.wh_ex = 0.0;
        }
        for m in &mut live.sys.machines {
            m.case_q = 0.0;
        }
    }
    let mut intake = Decim::new(live.k);
    let mut exhaust = Decim::new(live.k);
    for frame in std::slice::from_raw_parts_mut(out, frames * 2).chunks_exact_mut(2) {
        for _ in 0..live.k {
            live.move_throttle();
            let [left, right, air, _] = live.sys.advance();
            if let (Some(a), Some(e)) = (intake.push(air), exhaust.push(0.5 * (left + right))) {
                frame[0] = a as f32;
                frame[1] = e as f32;
            }
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn es_frame_ptr(l: *const Live) -> *const f32 {
    (*l).frame.as_ptr()
}
#[no_mangle]
pub unsafe extern "C" fn es_frame_len(l: *const Live) -> usize {
    (*l).frame.len()
}
#[no_mangle]
pub unsafe extern "C" fn es_frame_seq(l: *const Live) -> u32 {
    (*l).frame_seq
}
#[no_mangle]
pub unsafe extern "C" fn es_rpm(l: *const Live) -> f64 {
    (*l).sys.rpm()
}
/// 0 balanced, 1 rear, 2 engine bay, 3 cabin.
#[no_mangle]
pub unsafe extern "C" fn es_set_listener(l: *mut Live, index: usize) {
    (*l).listener.select(index);
}
#[no_mangle]
pub unsafe extern "C" fn es_set_throttle(l: *mut Live, x: f64) {
    if x.is_finite() {
        (*l).throttle_target = x.clamp(0.0, 1.0);
    }
}
#[no_mangle]
pub unsafe extern "C" fn es_set_drive(l: *mut Live, on: u32) {
    (*l).set_drive(on != 0);
}
#[no_mangle]
pub unsafe extern "C" fn es_set_auto(l: *mut Live, on: u32) {
    if let Mode::Drive(d) = &mut (*l).sys.mode {
        d.auto = on != 0;
    }
}
#[no_mangle]
pub unsafe extern "C" fn es_set_brake(l: *mut Live, x: f64) {
    if let Mode::Drive(d) = &mut (*l).sys.mode {
        if x.is_finite() {
            d.brake = x.clamp(0.0, 1.0);
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn es_shift(l: *mut Live, dir: i32) {
    if let Mode::Drive(d) = &mut (*l).sys.mode {
        let g = d.gear as i32 + dir.signum();
        if g >= 0 && (g as usize) < d.gears.len() && d.shifting <= 0.0 {
            d.gear = g as usize;
            d.shifting = d.shift_time;
        }
    }
}

/// Range of the live mixture control (equivalence ratio).
pub const PHI_MIN: f64 = 0.7;
pub const PHI_MAX: f64 = 1.7;

/// Fuel-air equivalence ratio, clamped to PHI_MIN..PHI_MAX (1.0 is stoichiometric).
#[no_mangle]
pub unsafe extern "C" fn es_set_phi(l: *mut Live, phi: f64) {
    if phi.is_finite() {
        (*l).sys.phi = phi.clamp(PHI_MIN, PHI_MAX);
    }
}
/// Share of overrun cycles that are fueled instead of cut, 0..1.
#[no_mangle]
pub unsafe extern "C" fn es_set_overrun_fuel(l: *mut Live, x: f64) {
    if x.is_finite() {
        (*l).sys.overrun_fuel = x.clamp(0.0, 1.0);
    }
}
/// Lift-off pops, 0..1: how much fuel wets the port walls and feeds the first cycles after
/// the throttle shuts (0 = none, the original model).
#[no_mangle]
pub unsafe extern "C" fn es_set_liftoff_pops(l: *mut Live, x: f64) {
    if x.is_finite() {
        (*l).sys.liftoff = x.clamp(0.0, 1.0);
    }
}
/// Turbo blow-off valve routing while running: 0 none (shut), 1 recirculating, 2 venting to the
/// air. Returns 1 if the engine has a turbo, 0 otherwise (nothing changes then).
#[no_mangle]
pub unsafe extern "C" fn es_set_blowoff(l: *mut Live, mode: u32) -> u32 {
    let m = match mode {
        0 => "none",
        1 => "recirc",
        _ => "vent",
    };
    (*l).sys.set_blowoff(m) as u32
}
/// Turbo whistle stand-in gain while running (0 = none, 1.0 is the default, clamped to 0..16).
#[no_mangle]
pub unsafe extern "C" fn es_set_whistle(l: *mut Live, x: f64) {
    if x.is_finite() {
        (*l).sys.set_whistle(x);
    }
}
/// Rev limiter: 0 cuts fuel, 1 cuts spark.
#[no_mangle]
pub unsafe extern "C" fn es_set_limiter(l: *mut Live, spark: u32) {
    (*l).sys.limiter_kind = if spark != 0 { Limiter::SparkCut } else { Limiter::FuelCut };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttle_transient_requires_both_motion_and_high_level() {
        let mut detector = ThrottleTransient::default();
        for _ in 0..4800 {
            assert_eq!(detector.gain(0.9, -0.8, 0.), 1.);
        }
        let mut quiet = ThrottleTransient::default();
        for i in 0..9600 {
            let throttle = (i as f64 / 400.).min(1.);
            assert_eq!(quiet.gain(0.11, -0.07, throttle), 1.);
            let gain = detector.gain(0.9, -0.8, throttle);
            assert!(gain > 0. && gain <= 1.);
            if i == 400 {
                assert!(gain < 0.3);
            }
            if i > 8000 {
                assert_eq!(gain, 1.);
            }
        }
    }

    #[test]
    fn plenum_peak_control_preserves_revs_and_steady_output() {
        let req = serde_json::json!({"engine":"cadillac_v16_452"});
        let mut live = Live::new(&req, 0, 1300.).unwrap();
        let mut original = Live::new(&req, 0, 1300.).unwrap();
        original.transient = None;
        let mut peaks = [0f32; 2];
        for i in 0..300 {
            let command = if i < 150 { 0.14 } else { 1. };
            let mut block = [0.; 192];
            for (session, peak) in [&mut live, &mut original].into_iter().zip(&mut peaks) {
                session.sys.mode = Mode::Dyno;
                session.throttle_target = command;
                session.process(&mut block);
                if (150..170).contains(&i) {
                    *peak = block.iter().fold(*peak, |max, x| max.max(x.abs()));
                }
            }
            assert_eq!(live.sys.torque, original.sys.torque);
            assert_eq!(live.sys.omega, original.sys.omega);
            if i > 250 {
                assert!(live.transient.as_ref().unwrap().movement < 0.05);
            }
        }
        assert!(peaks[0] < 0.8 * peaks[1], "{peaks:?}");
    }

    #[test]
    fn turbo_load_is_audible_and_release_returns_to_baseline() {
        let req = serde_json::json!({"engine":"honda_k20c1","overrides":{}});
        let mut live = Live::new(&req, 0, 3500.).unwrap();
        live.sys.mode = Mode::Dyno;
        let mut block = [0.; 256];
        let [light, full, back] = [0.1, 1., 0.1].map(|throttle| {
            live.throttle_target = throttle;
            let mut energy = 0.;
            for i in 0..1125 {
                live.process(&mut block);
                if i >= 750 {
                    energy += block.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>();
                }
            }
            10. * (energy / 96000.).log10()
        });
        assert!(full - light > 2., "{light} to {full} dBFS");
        assert!((back - light).abs() < 0.5, "{light} to {back} dBFS");
    }

    #[test]
    fn ls9_launch_builds_revs_before_the_normal_upshift() {
        let mut live = Live::new(&serde_json::json!({"engine":"gm_ls9","overrides":{}}), 0, 0.).unwrap();
        live.set_drive(true);
        let mut block = [0.; 256]; // stereo, 375 callbacks per second
        for _ in 0..375 {
            live.process(&mut block);
        }
        live.throttle_target = 1.;
        let mut early_rpm = 0.;
        let mut locked = false;
        for i in 1..=375 * 6 {
            live.process(&mut block);
            let Mode::Drive(d) = &live.sys.mode else { unreachable!() };
            let rpm = live.sys.rpm();
            assert!(rpm > live.sys.spec.idle * 0.8 && block.iter().all(|v| v.is_finite()));
            if i == 375 / 2 {
                early_rpm = rpm;
            }
            if i == 375 * 2 {
                // The old launch held ~3950 rpm from 0.4 through 2.4 seconds.
                assert!(rpm > early_rpm + 400., "launch plateau: {early_rpm} to {rpm} rpm");
                assert!(d.locked && d.gear == 0 && d.v > 10.);
            }
            if d.gear == 1 {
                assert!(locked && rpm >= 0.95 * live.sys.spec.redline);
                return;
            }
            locked |= d.locked;
        }
        panic!("no automatic upshift");
    }
}
