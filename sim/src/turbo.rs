//! Turbochargers: a compressor and a turbine on one shaft, moving gas between the simulator's
//! volumes like the throttle orifices do (see docs/physics.md, "Turbochargers").
//!
//! - Compressor: a speed line in non-dimensional form, isentropic head coefficient against flow
//!   coefficient, as the Moore-Greitzer cubic: rising from the shut-off head at zero flow to its
//!   peak at the surge line, falling past the design point to choke, and carried on through
//!   reverse flow. Pressure ratio follows from the head and the tip speed, so the map scales with
//!   speed as the Casey-Robinson relations do. The flow through it is a state (the Greitzer duct):
//!   d(mdot)/dt = A/L (p_in * PR(mdot) - p_out), so surge oscillation can emerge. Forward flow
//!   gains enthalpy (isentropic head / efficiency), which is the work taken from the shaft.
//! - Turbine: a quasi-steady nozzle (the existing orifice flow) from each turbine inlet volume to
//!   the turbine outlet volume; the gas gives up efficiency x isentropic enthalpy drop, with the
//!   efficiency a parabola in blade speed ratio peaking at 0.7; no reverse flow through the wheel.
//! - Shaft: one inertia; its kinetic energy takes turbine work, gives compressor work and bearing
//!   loss, so lag emerges.
//! - Wastegate: an orifice from turbine inlet to outlet, opened by a spring-and-diaphragm actuator
//!   fed with charge pressure. Blow-off valve: an orifice from the throttle inlet to a vent pipe
//!   open to the air (whose jet noise is the tailpipe's Lighthill term) or back to the compressor
//!   inlet, opened by charge pressure above manifold pressure.
//! - Whistle: a stand-in, not physics (the 1D model has no blades): sound radiated from the turbo,
//!   added to the intake stem at blade-pass frequencies of the simulated shaft speed, its size from
//!   the simulated pressure rise, tip speed and surge margin.

use crate::acoustics::{band_noise, Svf};
use crate::boost::{orifice_between, Intercooler};
use crate::engine::Volume;
use crate::gas::*;
use std::f64::consts::PI;

const TAU: f64 = 2.0 * PI;

/// One turbine inlet (a scroll fed by one or more exhaust collectors).
pub struct Scroll {
    pub x: usize,
    pub area: f64,
    pub mdot: f64,
}

/// Electronic boost control: the ECU bleeds the wastegate actuator's signal (a frequency valve)
/// with a duty cycle, from a PI loop on manifold boost against its target.
pub struct BoostCtrl {
    pub target: f64,
    pub kp: f64,
    pub ki: f64,
    pub integ: f64,
    pub duty: f64,
    pub max_duty: f64,
    /// feed-forward duty: what holds the spring's crack pressure at the target
    pub ff: f64,
}

pub struct Wastegate {
    pub area: f64,
    pub p_crack: f64,
    pub p_span: f64,
    pub tau: f64,
    /// the volume whose pressure feeds the actuator (compressor outlet)
    pub sense: usize,
    pub x: f64,
    pub mdot: f64,
    pub ctrl: Option<BoostCtrl>,
    /// the manifold, for the boost controller
    pub plenum: usize,
}

pub struct Bov {
    /// throttle inlet volume; the vent volume (feeding a short pipe open to the air) and the
    /// compressor inlet (recirculating). `mode` picks one, and can change while running:
    /// 0 none (the valve stays shut), 1 recirculating, 2 venting
    pub from: usize,
    pub vent: usize,
    pub recirc: usize,
    pub mode: u8,
    pub area: f64,
    pub dp_open: f64,
    pub dp_full: f64,
    pub tau: f64,
    pub plenum: usize,
    pub x: f64,
    pub mdot: f64,
}

pub struct Turbo {
    // compressor
    pub u: usize,
    pub d: usize,
    pub d2: f64,
    pub a_duct: f64,
    pub l_duct: f64,
    pub phi_d: f64,
    pub eta_c: f64,
    /// Moore-Greitzer cubic: shut-off head, semi-height H, semi-width W (in flow coefficient)
    pub psi0: f64,
    pub h: f64,
    pub w: f64,
    /// flow coefficient where the speed line's head reaches zero (choke), and the inducer area
    pub phi_c: f64,
    pub a_ind: f64,
    /// design tip speed: the map's flow coefficients shrink below it (see `scale`)
    pub u2_d: f64,
    pub mdot_c: f64,
    // turbine
    pub scrolls: Vec<Scroll>,
    pub y: usize,
    pub d_t: f64,
    pub eta_t: f64,
    pub bsr_w: f64,
    // shaft
    pub inertia: f64,
    pub omega: f64,
    pub c_bear: f64,
    pub wg: Option<Wastegate>,
    pub bov: Option<Bov>,
    pub ic: Option<Intercooler>,
    // aerodynamic turbocharger acoustic state (broadband rush + breathy resonant noise, no raw sine whistles)
    pub whistle: f64,
    /// highest resonant frequency allowed: 0.45 of the engine's sample rate (not of a substep's) and 20 kHz
    pub f_max: f64,
    pub blades: f64,
    pub splitters: f64,
    wh_rng: Rng,
    wh_pu_lp: f64,
    wh_tract_lp: f64,
    wh_air_lp: f64,
    wh_omega_lp: f64,
    wh_chop_phase: f64,
    wh_air_lo_svf: Svf,
    wh_air_hi_svf: Svf,
    wh_spool_1x_svf: Svf,
    wh_spool_2x_svf: Svf,
    wh_bpf_svf: Svf,
    wh_surge_svf: Svf,
    wh_thump_svf: Svf,
    wh_turb_svf: Svf,
    wh_wg_svf: Svf,
    wh_bov_svf: Svf,
    // last step, for telemetry and checks
    pub pr_c: f64,
    pub phi: f64,
    pub surge_margin: f64,
    pub p_comp: f64,
    pub p_turb: f64,
    /// compressor/intake-side acoustic pressure at 1 m (Pa)
    pub wh_q: f64,
    /// turbine/wastegate exhaust-side acoustic pressure at 1 m (Pa)
    pub wh_ex: f64,
    /// blow-off valve choked seat hiss at 1 m (Pa), zeroed when not venting
    pub wh_bov: f64,
    // cumulative
    pub w_t: f64,
    pub w_c: f64,
    pub w_b: f64,
    pub m_c: f64,
    pub m_t: f64,
    pub m_wg: f64,
    pub m_bov: f64,
    pub e_wh: f64,
}

impl Turbo {
    /// Flow coefficient at the surge line at the design tip speed (multiply by `scale(u2)` elsewhere).
    pub fn surge_phi(&self) -> f64 {
        2.0 * self.w
    }
    /// How the speed line's flow coefficients shrink at lower tip speed (an estimate).
    #[inline]
    pub fn scale(&self, u2: f64) -> f64 {
        (0.55 + 0.45 * u2 / self.u2_d).clamp(0.55, 1.1)
    }
    /// Isentropic head coefficient on the speed line at flow coefficient phi.
    #[inline]
    pub fn psi(&self, phi: f64) -> f64 {
        if phi <= 2.0 * self.w {
            // left of the surge line, and reverse flow: the Moore-Greitzer cubic
            let x = phi / self.w - 1.0;
            self.psi0 + self.h * (1.0 + 1.5 * x - 0.5 * x * x * x)
        } else {
            // the stable branch: falls from the peak at the surge line to zero head at choke
            let r = (phi - 2.0 * self.w) / (self.phi_c - 2.0 * self.w);
            (self.psi0 + 2.0 * self.h) * (1.0 - r * r)
        }
    }
    /// Compressor efficiency at flow coefficient phi (peak at the design flow, an estimate).
    #[inline]
    pub fn eta(&self, phi: f64) -> f64 {
        let r = (phi - self.phi_d) / self.phi_d;
        (self.eta_c * (1.0 - 0.8 * r * r)).clamp(0.3, self.eta_c)
    }
    /// Tip speed used by the map: the real one, but not below a floor so the map does not
    /// become singular as the shaft stops (the map then reads as a mild flow resistance).
    #[inline]
    fn u2_map(&self) -> f64 {
        (0.5 * self.omega * self.d2).max(40.0)
    }
    /// Pressure ratio on the speed line for mass flow m at inlet density rho and temperature t.
    #[inline]
    pub fn pr_at(&self, m: f64, rho: f64, t: f64) -> f64 {
        let u2 = self.u2_map();
        let phi = m / (rho * u2 * self.d2 * self.d2) / self.scale(u2);
        if phi > self.phi_c {
            // past choke the wheel adds no head; the passage is a loss of about one dynamic head
            // of the flow above the choke flow (a windmilling wheel is a mild restriction, not a wall)
            let v = m / (rho * self.a_ind);
            let vc = self.phi_c * self.scale(u2) * u2 * self.d2 * self.d2 / self.a_ind;
            return (1.0 - 0.5 * rho * (v * v - vc * vc) / (rho * R_GAS * t)).max(0.3);
        }
        let b = 1.0 + self.psi(phi) * u2 * u2 / (CP * t);
        let b2 = b * b;
        b2 * b2
    }

    pub fn step(&mut self, vols: &mut [Volume], dt: f64) {
        // ---- compressor: Greitzer duct, semi-implicit in its own flow and the two volumes' answer to it
        let (pu, tu, rho_u, vu) = (vols[self.u].p(), vols[self.u].t(), vols[self.u].rho(), vols[self.u].v);
        let (pd, td, vd) = (vols[self.d].p(), vols[self.d].t(), vols[self.d].v);
        let k = self.a_duct / self.l_duct;
        let m0 = self.mdot_c;
        let stiff = GAMMA * R_GAS * (tu / vu + td / vd) * dt;
        let f = |m: f64| k * (pu * self.pr_at(m, rho_u, tu) - pd - stiff * (m - m0));
        let dm_fd = 1e-4 + 1e-3 * m0.abs();
        let f0 = f(m0);
        let df = (f(m0 + dm_fd) - f0) / dm_fd;
        let mut m1 = m0 + dt * f0 / (1.0 - dt * df).max(0.2);
        // never more than a share of what the donor holds in one step
        let cap = 0.3 * if m1 >= 0.0 { vols[self.u].m } else { vols[self.d].m } / dt;
        m1 = m1.clamp(-cap, cap);
        self.mdot_c = m1;
        let dm = m1 * dt;
        let u2 = 0.5 * self.omega * self.d2;
        let u2m = self.u2_map();
        let phi = m1 / (rho_u * u2m * self.d2 * self.d2) / self.scale(u2m);
        self.phi = phi;
        self.pr_c = self.pr_at(m1, rho_u, tu);
        self.surge_margin = phi / self.surge_phi() - 1.0;
        let w_c;
        if dm >= 0.0 {
            // forward: the head the wheel puts in at this flow, over its efficiency
            let dh = self.psi(phi).max(0.02) * u2 * u2 / self.eta(phi);
            let h = CP * tu;
            vols[self.u].dm -= dm;
            vols[self.u].de -= dm * h;
            vols[self.d].dm += dm;
            vols[self.d].de += dm * (h + dh);
            w_c = dm * dh;
        } else {
            // reverse flow (deep surge): the outlet's gas goes back, churned by the wheel
            let dh = 0.5 * u2 * u2;
            let h = CP * td;
            vols[self.d].dm += dm;
            vols[self.d].de += dm * h;
            vols[self.u].dm -= dm;
            vols[self.u].de -= dm * (h + dh);
            w_c = -dm * dh;
        }
        self.m_c += dm;

        // ---- turbine scrolls: quasi-steady nozzles, no reverse flow through the wheel
        let mut w_t = 0.0;
        let (py, vy) = (vols[self.y].p(), vols[self.y].v);
        let u_t = 0.5 * self.omega * self.d_t;
        let mut px_max = py;
        for s in self.scrolls.iter_mut() {
            let (px, tx, vx, mx) = (vols[s.x].p(), vols[s.x].t(), vols[s.x].v, vols[s.x].m);
            px_max = px_max.max(px);
            s.mdot = 0.0;
            if px <= py {
                continue;
            }
            let mut m = orifice_mdot(s.area, px, tx, py) * dt;
            m = exchange_mass(m, px - py, tx, vx, vy).min(0.3 * mx);
            let dhs = CP * tx * (1.0 - pow_gm1_g(py / px));
            let eta = if dhs > 1.0 {
                let bsr = u_t / (2.0 * dhs).sqrt();
                let r = (bsr - 0.7) / self.bsr_w;
                (self.eta_t * (1.0 - r * r)).max(0.0)
            } else {
                0.0
            };
            let w = m * eta * dhs;
            vols[s.x].dm -= m;
            vols[s.x].de -= m * CP * tx;
            vols[self.y].dm += m;
            vols[self.y].de += m * CP * tx - w;
            w_t += w;
            s.mdot = m / dt;
            self.m_t += m;
        }

        // ---- wastegate: spring and diaphragm fed with charge pressure
        if let Some(wg) = self.wg.as_mut() {
            let mut boost = vols[wg.sense].p() - P_ATM;
            if let Some(c) = wg.ctrl.as_mut() {
                // the ECU holds the gate shut below target by bleeding the actuator's signal
                // feed-forward plus PI; the integral only works near the target (no wind-up while spooling)
                let b = vols[wg.plenum].p() - P_ATM;
                let err = (c.target - b) / 1e5;
                if b > 0.6 * c.target {
                    c.integ = (c.integ + c.ki * err * dt).clamp(-0.2, 0.2);
                }
                c.duty = (c.ff + c.kp * err.clamp(-0.3, 0.3) + c.integ).clamp(0.0, c.max_duty);
                boost *= 1.0 - c.duty;
            }
            let target = ((boost - wg.p_crack) / wg.p_span).clamp(0.0, 1.0);
            wg.x += (target - wg.x) * (dt / wg.tau).min(1.0);
            wg.mdot = 0.0;
            if wg.x > 1e-4 {
                for s in &self.scrolls {
                    let (m, _) = orifice_between(vols, s.x, self.y, wg.area * wg.x / self.scrolls.len() as f64, dt, None);
                    wg.mdot += m;
                }
                self.m_wg += wg.mdot * dt;
            }
        }
        // ---- blow-off valve: charge pressure above manifold pressure lifts it
        if let Some(b) = self.bov.as_mut() {
            let dp = vols[b.from].p() - vols[b.plenum].p();
            let target = if b.mode == 0 { 0.0 } else { ((dp - b.dp_open) / (b.dp_full - b.dp_open)).clamp(0.0, 1.0) };
            b.x += (target - b.x) * (dt / b.tau).min(1.0);
            b.mdot = 0.0;
            if b.x > 1e-4 {
                let to = if b.mode == 2 { b.vent } else { b.recirc };
                b.mdot = orifice_between(vols, b.from, to, 0.8 * b.area * b.x, dt, None).0;
                self.m_bov += b.mdot * dt;
            }
        }
        if let Some(ic) = self.ic.as_mut() {
            let (m, q) = orifice_between(vols, ic.from, ic.to, ic.area, dt, Some((ic.eff, ic.t_cool)));
            ic.mdot = m;
            ic.q_out += q;
        }

        // ---- Aerodynamic turbocharger acoustic model
        // Real turbochargers are dominated by broadband inducer/diffuser air rush with a breathy,
        // noise-excited resonant spool formant (filtered noise, NOT pure sine oscillators).
        self.wh_q = 0.0;
        self.wh_ex = 0.0;
        self.wh_bov = 0.0;
        let fs = 1.0 / dt;
        // Track inlet airbox pressure ripple so induction air rush pulses naturally with cylinder suction.
        let a_pu = 1.0 - (-TAU * 45.0 * dt).exp();
        self.wh_pu_lp += a_pu * (pu - self.wh_pu_lp);
        let pu_mod = (1.0 + 3.2 * (pu - self.wh_pu_lp) / P_ATM).clamp(0.65, 1.40);
        // Track shaft acceleration (spool-up / spool-down transients are when turbo whine stands out most).
        let a_om = 1.0 - (-TAU * 3.5 * dt).exp();
        self.wh_omega_lp += a_om * (self.omega - self.wh_omega_lp);
        let spool_trans = ((self.omega - self.wh_omega_lp).abs() / (self.omega.max(500.0) * 0.15)).clamp(0.0, 1.0);

        // Choked blow-off valve seat hiss (follows real vent flow, independent of whistle gain)
        if let Some(b) = self.bov.as_ref() {
            if b.mode == 2 && b.mdot > 1e-4 {
                let dp_bov = ((vols[b.from].p() - P_ATM) / P_ATM).max(0.0);
                let fc_bov = (2400.0 + 2400.0 * dp_bov.min(2.0)).clamp(2200.0, 7200.0);
                let hiss = band_noise(&mut self.wh_bov_svf, &mut self.wh_rng, fc_bov, 1.35, fs);
                self.wh_bov = 0.72 * (b.mdot * 8.0).min(1.8) * dp_bov.sqrt().min(1.6) * hiss;
            }
        }

        if self.whistle > 0.0 && self.omega > 100.0 {
            let f_rot = self.omega / TAU;
            let tip = (u2 / 400.0).min(1.5);
            let pr_ex = (self.pr_c - 1.0).max(0.0);
            let forward = (phi / self.surge_phi()).clamp(0.0, 1.0);
            let u_ind = (m1.max(0.0) / (rho_u * self.a_ind.max(1e-5))).min(300.0);
            let near_surge = (1.0 - self.surge_margin / 0.35).clamp(0.0, 1.0);
            let near_choke = ((phi / self.phi_c - 0.78) / 0.22).clamp(0.0, 1.0);

            // Recirculating street airboxes (e.g. modern OEM Civic Type R) heavily damp compressor
            // whine compared to open/vented competition rally intakes (Audi S1 E2, Peugeot T16).
            let is_street_box = self.bov.as_ref().is_some_and(|b| b.mode == 1);

            // 1. Dominant broadband compressor induction & diffuser air rush ("jet whoosh", ~75-85% of turbo energy).
            let fc_lo = (480.0 + 9.5 * u_ind + 2.8 * u2).clamp(450.0, 2600.0);
            let fc_hi = (1750.0 + 14.0 * u_ind + 4.8 * u2 + 1200.0 * near_choke - 450.0 * near_surge)
                .clamp(1400.0, 5800.0);
            let air_lo = band_noise(&mut self.wh_air_lo_svf, &mut self.wh_rng, fc_lo, 0.78, fs);
            let air_hi = band_noise(&mut self.wh_air_hi_svf, &mut self.wh_rng, fc_hi, 0.92, fs);
            let air_raw = 0.62 * air_lo + 0.38 * air_hi;
            let a_air_lp = 1.0 - (-TAU * 6200.0 * dt).exp();
            self.wh_air_lp += a_air_lp * (air_raw - self.wh_air_lp);
            let air_amp = (0.070 + 0.17 * pr_ex + 0.24 * near_choke + 0.20 * near_surge)
                * tip * (0.25 + 0.75 * forward) * if is_street_box { 1.0 } else { 1.35 };

            // 2. Breathy resonant aerodynamic spool whine: turbulent inflow noise filtered through
            //    shaft-tracking SVF resonances (Q ~ 6.5..9). This creates a genuine rushing jet-like
            //    spool pitch (~4-9 dB above local air rush) instead of a shrill dentist's-drill sine.
            let q_spool = if is_street_box { 6.5 } else { 8.8 };
            let mut spool_whine = 0.0;
            if f_rot > 180.0 && f_rot < self.f_max {
                let edge = ((self.f_max - f_rot) / 2000.0).min(1.0);
                // Natural acoustic attenuation in the 2.5-4.5 kHz ear-sensitivity band so fast small
                // OEM turbos (~180k rpm, 3 kHz) stay warm and breathy rather than piercing.
                let ear_roll = 1.0 / (1.0 + (f_rot / 2100.0).powi(2));
                let n1 = band_noise(&mut self.wh_spool_1x_svf, &mut self.wh_rng, f_rot, q_spool, fs);
                spool_whine += n1 * edge * ear_roll;
            }
            let f_2x = 2.0 * f_rot;
            if f_2x > 360.0 && f_2x < self.f_max {
                let edge = ((self.f_max - f_2x) / 2000.0).min(1.0);
                let ear_roll = 1.0 / (1.0 + (f_2x / 3200.0).powi(2));
                let n2 = band_noise(&mut self.wh_spool_2x_svf, &mut self.wh_rng, f_2x, q_spool * 0.85, fs);
                spool_whine += 0.34 * n2 * edge * ear_roll;
            }
            // Subtle high-frequency blade-pass aerodynamic sheen (broadened noise resonance, fades cleanly at f_max).
            let f_bpf = self.blades * f_rot;
            let mut bpf_sheen = 0.0;
            if f_bpf > 800.0 && f_bpf < self.f_max {
                let edge = ((self.f_max - f_bpf) / 2500.0).min(1.0);
                let roll = 1.0 / (1.0 + (f_bpf / 6500.0).powi(2));
                bpf_sheen = band_noise(&mut self.wh_bpf_svf, &mut self.wh_rng, f_bpf, 8.0, fs) * edge * roll;
            }
            // Spool whine peaks proportionally during spool-up / mid-boost transitions and tapers smoothly
            // at steady WOT rather than blasting relentlessly on top of the exhaust.
            let trans_boost = 1.0 + 0.55 * spool_trans;
            let spool_env = (tip * (0.24 + 0.72 * pr_ex.sqrt())).min(1.75) * trans_boost * (0.35 + 0.65 * forward);
            let whine_mix = if is_street_box { 0.055 } else { 0.21 };
            let bpf_mix = if is_street_box { 0.015 } else { 0.055 };

            // 3. Authentic multi-chop compressor surge flutter ("stu-tu-tu" rally flutter) on reverse flow / stall.
            let reverse = (-phi / self.surge_phi()).clamp(0.0, 1.0);
            let back_pressure = ((pd - pu) / pu).max(0.0);
            let surge_pa = if reverse > 1e-4 && back_pressure > 1e-4 {
                // Real compressor stall chops airflow at ~11-17 Hz (Greitzer Helmholtz stall rhythm)
                let f_chop = (10.5 + 6.5 * tip).clamp(9.0, 19.0);
                self.wh_chop_phase = (self.wh_chop_phase + TAU * f_chop * dt) % TAU;
                let chop_env = (0.5 + 0.5 * self.wh_chop_phase.sin()).powi(2);
                let fc_surge = (700.0 + 0.72 * f_rot).clamp(750.0, 2600.0);
                let chirp = band_noise(&mut self.wh_surge_svf, &mut self.wh_rng, fc_surge, 3.2, fs) * (0.25 + 0.75 * chop_env);
                let thump = band_noise(&mut self.wh_thump_svf, &mut self.wh_rng, 190.0, 1.35, fs) * (0.4 + 0.6 * chop_env);
                back_pressure * reverse * (1.35 * chirp + 0.55 * thump)
            } else {
                0.0
            };

            let tract_hz = if is_street_box { 2900.0 } else { 6200.0 };
            let tract_gain = if is_street_box { 0.50 } else { 0.95 };
            let raw_in = pu_mod * (air_amp * self.wh_air_lp + spool_env * (whine_mix * spool_whine + bpf_mix * bpf_sheen))
                + surge_pa;
            let a_tr = 1.0 - (-TAU * tract_hz * dt).exp();
            self.wh_tract_lp += a_tr * (raw_in - self.wh_tract_lp);
            self.wh_q = self.whistle * tract_gain * self.wh_tract_lp;

            // 4. Exhaust-side turbine scroll turbulence & wastegate dump rush (purely aerodynamic — no sine tone).
            let er_ex = ((px_max - py) / py.max(1e4)).max(0.0);
            let turb_mod = (er_ex / (er_ex + 0.40)).clamp(0.0, 1.0);
            let fc_turb = (950.0 + 0.55 * f_rot).clamp(900.0, 3200.0);
            let turb_rush = 0.045 * tip * turb_mod
                * band_noise(&mut self.wh_turb_svf, &mut self.wh_rng, fc_turb, 1.15, fs);
            let wg_hiss = if let Some(wg) = self.wg.as_ref() {
                if wg.mdot > 1e-4 {
                    let fc_wg = (1250.0 + 1600.0 * er_ex.min(2.0)).clamp(1200.0, 4400.0);
                    let n_wg = band_noise(&mut self.wh_wg_svf, &mut self.wh_rng, fc_wg, 1.0, fs);
                    0.18 * (wg.mdot * 8.0).min(1.6) * er_ex.sqrt().min(1.5) * n_wg
                } else {
                    0.0
                }
            } else {
                0.0
            };
            self.wh_ex = self.whistle * (turb_rush + wg_hiss);
        }

        // ---- shaft: kinetic energy in, out and lost in the bearings
        let w_b = self.c_bear * self.omega * self.omega * dt;
        let e = (0.5 * self.inertia * self.omega * self.omega + w_t - w_c - w_b).max(0.0);
        self.omega = (2.0 * e / self.inertia).sqrt();
        self.p_comp = w_c / dt;
        self.p_turb = w_t / dt;
        self.w_t += w_t;
        self.w_c += w_c;
        self.w_b += w_b;
    }

    pub fn new_whistle_rng(seed: u64) -> Rng {
        Rng((seed ^ 0x7B0_5EED_0F_F1CE) | 1)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(u: usize, d: usize, scrolls: Vec<Scroll>, y: usize, t: &crate::spec::TurboSpec, seed: u64) -> Turbo {
        // Moore-Greitzer cubic through the shut-off head and the peak at the surge line; the design
        // flow sits at 1.25 times the surge flow
        // surge line at phi_d / surge_ratio: the cubic's peak sits there (2W)
        let w = 0.5 * t.phi_d / t.surge_ratio;
        let h = 0.5 * (t.psi_peak - t.psi_shut);
        let omega_ref = {
            // bearing loss is given at the design speed: tip speed for the design head at the boost target is not known here,
            // so take a typical design tip speed of 350 m/s (estimate)
            2.0 * 350.0 / t.d2
        };
        Turbo {
            u,
            d,
            d2: t.d2,
            a_duct: PI / 4.0 * t.duct_d * t.duct_d,
            l_duct: t.duct_len,
            phi_d: t.phi_d,
            eta_c: t.eta_c,
            psi0: t.psi_shut,
            h,
            w,
            phi_c: t.phi_d * t.choke_ratio,
            a_ind: PI / 4.0 * (0.7 * t.d2) * (0.7 * t.d2),
            u2_d: t.tip_d,
            mdot_c: 0.0,
            scrolls,
            y,
            d_t: t.turbine_d,
            eta_t: t.eta_t,
            bsr_w: t.bsr_width,
            inertia: t.inertia,
            omega: 0.15 * omega_ref,
            c_bear: t.bearing_w / (omega_ref * omega_ref),
            wg: None,
            bov: None,
            ic: None,
            whistle: t.whistle,
            f_max: 20_000.0,
            blades: t.blades as f64,
            splitters: t.splitters as f64,
            wh_rng: Self::new_whistle_rng(seed),
            wh_pu_lp: P_ATM,
            wh_tract_lp: 0.0,
            wh_air_lp: 0.0,
            wh_omega_lp: 0.15 * omega_ref,
            wh_chop_phase: 0.0,
            wh_air_lo_svf: Svf::default(),
            wh_air_hi_svf: Svf::default(),
            wh_spool_1x_svf: Svf::default(),
            wh_spool_2x_svf: Svf::default(),
            wh_bpf_svf: Svf::default(),
            wh_surge_svf: Svf::default(),
            wh_thump_svf: Svf::default(),
            wh_turb_svf: Svf::default(),
            wh_wg_svf: Svf::default(),
            wh_bov_svf: Svf::default(),
            pr_c: 1.0,
            phi: 0.0,
            surge_margin: 0.0,
            p_comp: 0.0,
            p_turb: 0.0,
            wh_q: 0.0,
            wh_ex: 0.0,
            wh_bov: 0.0,
            w_t: 0.0,
            w_c: 0.0,
            w_b: 0.0,
            m_c: 0.0,
            m_t: 0.0,
            m_wg: 0.0,
            m_bov: 0.0,
            e_wh: 0.0,
        }
    }

    pub fn shaft_rpm(&self) -> f64 {
        self.omega * 30.0 / PI
    }
}
