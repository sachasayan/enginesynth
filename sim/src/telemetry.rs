//! Common frame layout and crank-angle sampling for offline renders and the worklet.
use crate::engine::System;
use crate::gas::P_ATM;
use std::collections::VecDeque;

pub fn sample_counts(sys: &System, per_metre: f64) -> Vec<usize> {
    sys.pipes.iter().map(|p| ((p.len * per_metre).round() as usize).clamp(4, 400).min(p.n)).collect()
}

/// Fields specific to a session or a scene are filled in by the caller.
pub fn header(sys: &System, samples: &[usize], frame_floats: usize, rate: f64) -> serde_json::Value {
    let s = &sys.spec;
    let mut off = 8 + 6 * sys.cyls.len();
    let mut pipes = Vec::new();
    for (p, &sm) in sys.pipes.iter().zip(samples) {
        let dia: Vec<f64> = (0..sm).map(|kk| p.dia[((kk * p.n) / sm).min(p.n - 1)]).collect();
        let end = |e: crate::pipe::End| match e {
            crate::pipe::End::Closed => serde_json::json!({"type":"valve"}),
            crate::pipe::End::Ambient => serde_json::json!({"type":"ambient"}),
            crate::pipe::End::Volume(i) => serde_json::json!({"type":"volume","index":i,"name":sys.vols[i].name}),
        };
        pipes.push(serde_json::json!({"name":p.name,"kind":p.kind,"cyl":p.cyl,"group":p.group,"len":p.len,"samples":sm,"offset":off,"dia":dia,"left":end(p.left),"right":end(p.right)}));
        off += sm * 3;
    }
    let vols: Vec<_> = sys
        .vols
        .iter()
        .enumerate()
        .map(|(i, v)| serde_json::json!({"name":v.name,"vol":v.v,"offset":off + 2*i}))
        .collect();
    let sound = sys.sound_header(off + 2 * sys.vols.len() + sys.collectors.len());
    let pins: Vec<f64> = (0..s.n()).map(|i| s.pin_angle(i)).collect();
    let dirs: Vec<f64> = (0..s.n()).map(|i| s.bank_dir(s.bank[i])).collect();
    let (af_off, af_n) = sys.afterfire_layout(samples);
    let mut h = serde_json::json!({
        "frames": 0, "frame_floats": frame_floats,
        "globals": ["t","theta","rpm","throttle","torque","gear","speed","cut"],
        "cyl_fields": ["p","T","lift_in","lift_ex","burn","cycle_angle"], "cyl_offset": 8,
        "pipe_fields": ["p","T","u"], "vol_fields": ["p","T"],
        "p_atm": P_ATM, "spec": s, "kind": s.kind, "units": s.units(), "cycle_deg": s.cycle_deg(), "pin_angle": pins, "bank_dir": dirs,
        "pipes": pipes, "volumes": vols, "sound": sound, "audio_rate": crate::audio::RATE, "inner_rate": rate,
        "afterfire": {"offset": af_off, "count": af_n, "glow_ms": 25.0},
    });
    // supercharged engines only, so every other engine's header is unchanged
    if let Some(b) = sys.boost_header(samples) {
        h["boost"] = b;
    }
    if let Some(t) = sys.turbo_header(samples) {
        h["turbo"] = t;
    }
    h
}

struct Pending {
    time: f64,
    next_theta: f64,
    data: Vec<f32>,
}

/// A short queue of upcoming display times. At each crossing we keep the most
/// recent snapshot of that frame's target phase. Angles in System are unwrapped,
/// so the hot path needs comparisons, not two floating-point remainders per
/// pending frame per simulation step.
pub struct Strobe {
    rate: f64,
    start: f64,
    end: f64,
    degrees: [f64; 2],
    cycle: f64,
    last_phase: f64,
    prev_theta: f64,
    created: usize,
    pending: VecDeque<Pending>,
    spare: Vec<Vec<f32>>,
}

impl Strobe {
    // As before, cap prefetch at 14 future frames plus the current frame.
    const MAX_LOOK: usize = 14;

    pub fn new(sys: &System, frame_len: usize, rate: f64, start: f64, end: f64, degrees: [f64; 2]) -> Self {
        Self {
            rate,
            start,
            end,
            degrees,
            cycle: sys.spec.cycle_deg().to_radians(),
            last_phase: 0.0,
            prev_theta: sys.theta,
            created: 0,
            // One spare slot covers rounding exactly on a display boundary.
            pending: VecDeque::with_capacity(Self::MAX_LOOK + 2),
            spare: (0..Self::MAX_LOOK + 2).map(|_| Vec::with_capacity(frame_len)).collect(),
        }
    }

    /// Call once per inner sample. The caller owns a reusable, frame-sized output.
    pub fn step(&mut self, sys: &mut System, samples: &[usize], t: f64, out: &mut Vec<f32>) -> bool {
        if t > self.end && self.pending.is_empty() {
            return false;
        }
        let rpm = sys.rpm().max(60.0);
        let cycle_seconds = self.cycle * 30.0 / (std::f64::consts::PI * rpm);
        let look = ((self.rate * cycle_seconds).ceil() as usize + 1).clamp(2, Self::MAX_LOOK);
        let frame = ((t - self.start) * self.rate).floor().max(0.0) as usize;
        while t >= self.start - look as f64 / self.rate && self.created <= frame + look {
            let time = self.start + self.created as f64 / self.rate;
            if time > self.end {
                break;
            }
            let [lo, hi] = self.degrees;
            let step = (lo + (hi - lo) * (rpm / sys.spec.redline).min(1.0)).min(rpm * 6.0 / self.rate);
            self.last_phase = (self.last_phase + step.to_radians()).rem_euclid(self.cycle);
            let delta = (self.last_phase - self.prev_theta).rem_euclid(self.cycle);
            let next_theta = self.prev_theta + if delta == 0.0 { self.cycle } else { delta };
            let data = self.spare.pop().unwrap_or_else(|| Vec::with_capacity(out.len()));
            self.pending.push_back(Pending { time, next_theta, data });
            self.created += 1;
        }
        for p in &mut self.pending {
            if sys.theta >= p.next_theta {
                p.data.clear();
                sys.snapshot(samples, &mut p.data);
                p.next_theta += self.cycle;
            }
        }
        self.prev_theta = sys.theta;
        if !self.pending.front().is_some_and(|p| t >= p.time) {
            return false;
        }
        let mut p = self.pending.pop_front().unwrap();
        if p.data.is_empty() {
            // At startup a whole cycle may not have elapsed yet.
            sys.snapshot(samples, &mut p.data);
        } else {
            sys.refresh_readouts(samples, &mut p.data);
        }
        // Keep the address exported through es_frame_ptr stable.
        out.clear();
        out.extend_from_slice(&p.data);
        p.data.clear();
        self.spare.push(p.data);
        true
    }
}
