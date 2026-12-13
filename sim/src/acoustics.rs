//! Exhaust-port excitation, pipe wall losses and muffler packing.
//! These are reduced models. See docs/physics.md for the assumptions.
use crate::gas::{Rng, GAMMA, R_GAS};
use std::f64::consts::PI;

/// One independent process per cylinder (per face for a rotary).
pub(crate) struct PortNoise {
    rng: Rng,
    state: f64,
}

impl PortNoise {
    pub fn new(seed: u64, chamber: usize) -> Self {
        Self {
            rng: Rng::stream(seed, chamber),
            state: 0.0,
        }
    }

    pub fn close(&mut self) {
        self.state = 0.0;
    }

    /// Modulate the unsigned orifice flow before the conservative transfer.
    /// Use the upstream state, including when a pressure wave reverses flow.
    #[inline]
    pub fn flow(&mut self, mdot: f64, cda: f64, p: f64, t: f64, dt: f64) -> f64 {
        if mdot <= 0.0 || cda <= 0.0 {
            return 0.0;
        }
        let rt = R_GAS * t;
        let u = mdot * rt / (p * cda);
        let diameter = (4.0 * cda / PI).sqrt();
        let speed_of_sound = (GAMMA * rt).sqrt();
        // Convective time scale based on effective opening. Limit the corner
        // for tiny valve lifts and use the same bandwidth at all qualities.
        let fc = (0.24 * u / diameter).min(8000.0);
        // Trapezoidal one-pole decay. Innovation variance 1 - decay^2
        // maintains unit stationary variance even when the step size changes.
        let h = PI * fc * dt;
        self.state += (2.0 / (1.0 + h)) * (h.sqrt() * self.rng.noise() - h * self.state);
        // A bounded intensity that fades with the jet as pressures equalize.
        let intensity = 0.045 * u / (u + 0.05 * speed_of_sound);
        mdot * (1.0 + (intensity * self.state).clamp(-0.25, 0.25))
    }
    /// Modulate intake orifice flow with gentler port turbulence so intake
    /// stems carry realistic aerodynamic texture without altering mean fill.
    #[inline]
    pub fn intake_flow(&mut self, mdot: f64, cda: f64, p: f64, t: f64, dt: f64) -> f64 {
        if mdot <= 0.0 || cda <= 0.0 {
            return 0.0;
        }
        let rt = R_GAS * t;
        let u = mdot * rt / (p * cda);
        let diameter = (4.0 * cda / PI).sqrt();
        let speed_of_sound = (GAMMA * rt).sqrt();
        let fc = (0.22 * u / diameter).min(6000.0);
        let h = PI * fc * dt;
        self.state += (2.0 / (1.0 + h)) * (h.sqrt() * self.rng.noise() - h * self.state);
        let intensity = 0.032 * u / (u + 0.06 * speed_of_sound);
        mdot * (1.0 + (intensity * self.state).clamp(-0.20, 0.20))
    }
}

/// High-frequency amplitude loss in the reference lined chamber.
/// Balances damping of resonant 1D standing waves while preserving sharp
/// exhaust upper harmonics and blowdown kurtosis.
pub const MUFFLER_ABSORB: f64 = 0.28;
/// Packing corner frequency (Hz).
pub const MUFFLER_ABSORB_HZ: f64 = 520.0;

/// Unconditionally stable TPT state-variable filter shared across acoustic
/// turbulence, turbo/blower resonance, and mechanical modal synthesis.
#[derive(Clone, Copy, Default)]
pub(crate) struct Svf {
    pub ic1: f64,
    pub ic2: f64,
}

impl Svf {
    /// Bandpass output with unit peak gain at the center frequency.
    #[inline]
    pub fn bp(&mut self, x: f64, g: f64, k: f64) -> f64 {
        let v1 = (self.ic1 + g * (x - self.ic2)) / (1.0 + g * (g + k));
        let v2 = self.ic2 + g * v1;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        k * v1
    }
}

/// Rate-invariant bandpass white-noise helper: drives an SVF with unit-variance
/// noise and normalizes output RMS to ~1 across arbitrary step sizes `dt`.
#[inline]
pub(crate) fn band_noise(svf: &mut Svf, rng: &mut Rng, fc: f64, q: f64, fs: f64) -> f64 {
    let fc = fc.clamp(40.0, 0.42 * fs);
    let g = (PI * fc / fs).tan();
    let k = 1.0 / q.max(0.25);
    let y = svf.bp(rng.noise(), g, k);
    let norm = (PI * fc * k / fs).sqrt().max(1e-6);
    y / norm
}

fn setting(key: &str, default: f64) -> f64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

pub(crate) fn absorb_hz() -> f64 {
    setting("ENGSIM_ABSORB_HZ", MUFFLER_ABSORB_HZ).clamp(0.0, 24000.0)
}

/// Small-signal high-frequency loss coefficient. Divide by bore for Np/m.
/// Lined surface per unit volume scales as 1/D. Reference the existing
/// absorption setting to the library's 500 mm long, 170 mm bore chamber.
pub(crate) fn packing_coefficient() -> f64 {
    let fraction = setting("ENGSIM_ABSORB", MUFFLER_ABSORB).clamp(0.0, 1.0 - 1e-9);
    -(-fraction).ln_1p() * (0.17 / 0.50)
}

/// Equivalent moving mass of the lining, per unit volume of gas. Drag acts
/// on slip only. At low frequency the lining follows the mean gas velocity.
pub(crate) struct Liner {
    i: usize,
    mass: f64,
    velocity: f64,
}

impl Liner {
    pub fn new(i: usize, loss_per_metre: f64, rho: f64, sound_speed: f64, omega: f64) -> Self {
        // A drag rate gamma on momentum attenuates a travelling wave at
        // gamma / (2c) nepers per metre in the weak-damping limit.
        let gamma = 2.0 * sound_speed * loss_per_metre;
        Self {
            i,
            mass: rho * gamma / omega,
            velocity: 0.0,
        }
    }

    #[inline]
    pub fn step(&mut self, omega_dt: f64, rho: &[f64], mom: &mut [f64], ene: &mut [f64]) {
        let i = self.i;
        let inv = 1.0 / rho[i];
        let slip = mom[i] * inv - self.velocity;
        // Backward Euler on the coupled gas and liner momentum equations.
        // The implicit step cannot reverse slip, even for a large time step.
        let dv = omega_dt * slip / (1.0 + omega_dt * (1.0 + self.mass * inv));
        let impulse = self.mass * dv;
        mom[i] -= impulse;
        // Account for the energy stored in the liner. Dissipated relative
        // kinetic energy remains in the gas as heat, like the wall friction.
        ene[i] -= impulse * (self.velocity + 0.5 * dv);
        self.velocity += dv;
    }
}

/// Viscous + thermal boundary loss shared with the characteristic solver.
/// Sutherland viscosity at atmospheric pressure, Prandtl number 0.71.
pub(crate) fn wall_scale(t: f64) -> f64 {
    let mu = 1.458e-6 * t.powf(1.5) / (t + 110.4);
    let nu = mu * R_GAS * t / crate::gas::P_ATM;
    (1.0 + crate::gas::GM1 / 0.71_f64.sqrt()) * nu.sqrt()
}

// A short logarithmic quadrature for sqrt(s). The grid already diffuses
// short waves. Cover the resolved audio band with three relaxation poles.
const POLES: [f64; 3] = [40.0, 400.0, 4000.0];

/// Three wall velocities per cell. Their combined drag approximates
/// 2 * wall_scale * sqrt(s) / radius. The factor two converts amplitude
/// loss into a momentum sink, as for the muffler lining.
pub(crate) struct Wall {
    mass: [f64; 3],
    rates: [f64; 3],
    dt: f64,
    motions: Vec<[f64; 3]>,
}

impl Wall {
    pub fn new(t: f64, rho: f64, n: usize) -> Self {
        // Finite-band correction chosen for the decay of the resolved
        // low modes in the half-metre and one-metre tube checks.
        let scale = rho * 2.0 * wall_scale(t) * 10_f64.ln() / (PI * 0.91);
        Self {
            mass: POLES.map(|hz| scale / (2.0 * PI * hz).sqrt()),
            rates: [0.0; 3],
            dt: 0.0,
            motions: vec![[0.0; 3]; n],
        }
    }

    pub fn step(&mut self, dt: f64, four_d: &[f64], rho: &[f64], mom: &mut [f64], ene: &mut [f64]) {
        if dt != self.dt {
            self.dt = dt;
            self.rates = POLES.map(|hz| 1.0 - (-2.0 * PI * hz * dt).exp());
        }
        let a = self.rates;
        let [b0, b1, b2] = std::array::from_fn(|i| a[i] * self.mass[i]);
        let total = b0 + b1 + b2;
        let n = self.motions.len();
        let (four_d, rho, mom, ene) = (&four_d[..n], &rho[..n], &mut mom[..n], &mut ene[..n]);
        for (i, v) in self.motions.iter_mut().enumerate() {
            let ir = 0.5 * four_d[i];
            // Solve all three velocities against the same final gas
            // momentum. Positive weights keep u inside the input range.
            let u = (mom[i] + ir * (b0 * v[0] + b1 * v[1] + b2 * v[2])) / (rho[i] + ir * total);
            let mut work = 0.0;
            for j in 0..3 {
                let dv = a[j] * (u - v[j]);
                work += self.mass[j] * dv * (v[j] + 0.5 * dv);
                v[j] += dv;
            }
            mom[i] = rho[i] * u;
            ene[i] -= ir * work;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_relaxation_is_passive_even_with_changing_time_steps() {
        let mut wall = Wall::new(300., 1., 1);
        let (mut mom, mut ene) = ([35.0], [250000.0]);
        let mut kinetic = 0.5 * mom[0] * mom[0];
        for i in 0..4000 {
            let dt = if i % 2 == 0 { 1. / 48000. } else { 1. / 192000. };
            wall.step(dt, &[80.], &[1.], &mut mom, &mut ene);
            let mut energy = 0.;
            let mut momentum = mom[0];
            for (v, m) in wall.motions[0].iter().zip(wall.mass) {
                momentum += 40. * m * v;
                energy += 0.5 * 40. * m * v * v;
            }
            let next = energy + 0.5 * mom[0] * mom[0];
            assert!(next <= kinetic + 1e-10);
            assert!((momentum - 35.).abs() < 1e-9);
            assert!((energy + ene[0] - 250000.).abs() < 1e-7);
            kinetic = next;
        }
        assert!(mom[0] < 35.);
    }

    // Statistics at controlled upstream velocity, independent of orifice
    // pressure-ratio implementation. Check both filtering and intensity.
    fn fluctuations(rate: f64, u: f64, area: f64) -> (f64, f64, f64) {
        let mut noise = PortNoise::new(31415, 0);
        let p = 101325.0;
        let t = 650.0;
        let mdot = p / (R_GAS * t) * area * u;
        let mut sum = 0.0;
        let mut energy = 0.0;
        let mut lag = 0.0;
        let mut last = 0.0;
        let n = 96_000;
        for _ in 0..n {
            let x = noise.flow(mdot, area, p, t, 1.0 / rate) / mdot - 1.0;
            assert!(x.abs() <= 0.251);
            sum += x;
            energy += x * x;
            lag += last * x;
            last = x;
        }
        (sum / n as f64, (energy / n as f64).sqrt(), lag / energy)
    }

    #[test]
    fn flow_and_opening_set_bandwidth_without_sample_rate_gain() {
        let mut levels = Vec::new();
        for fs in [48_000.0, 96_000.0, 192_000.0] {
            let (mean, rms, lag) = fluctuations(fs, 180.0, 0.0006);
            let (_, weak, slow) = fluctuations(fs, 20.0, 0.0006);
            let (_, _, narrow) = fluctuations(fs, 180.0, 0.00015);
            assert!(mean.abs() < 0.002 && (0.035..0.045).contains(&rms));
            assert!(weak < 0.7 * rms && slow > lag && lag > narrow);
            levels.push(rms);
        }
        assert!((levels[0] - levels[2]).abs() < 0.001);
    }

    #[test]
    fn chambers_are_reproducible_and_uncorrelated() {
        let seed = 9;
        let mut a = PortNoise::new(seed, 0);
        let mut b = PortNoise::new(seed, 1);
        let mut copy = PortNoise::new(seed, 0);
        let mut xy = 0.0;
        let mut xx = 0.0;
        let mut yy = 0.0;
        let sample = |n: &mut PortNoise| n.flow(0.1, 0.0006, 150000.0, 800.0, 1. / 48000.) - 0.1;
        for _ in 0..50_000 {
            let (x, y) = (sample(&mut a), sample(&mut b));
            assert_eq!(x, sample(&mut copy));
            xy += x * y;
            xx += x * x;
            yy += y * y;
        }
        assert!((xy / (xx * yy).sqrt()).abs() < 0.04);
        a.close();
        assert_eq!(a.state, 0.0);
        assert_eq!(a.flow(0.0, 0.0, 101325.0, 600.0, 0.00001), 0.0);
    }

    #[test]
    fn liner_leaves_steady_flow_alone() {
        let mut cell = Liner::new(0, 0.45, 0.5, 500., 3800.);
        cell.velocity = 30.;
        let mut mom = [15.];
        let mut ene = [150000.];
        cell.step(0.04, &[0.5], &mut mom, &mut ene);
        assert_eq!((mom[0], ene[0], cell.velocity), (15., 150000., 30.));
    }

    #[test]
    fn liner_dissipates_slip_and_conserves_energy_and_momentum() {
        let omega = std::f64::consts::TAU * 600.0;
        for dt in [1. / 192000., 1. / 48000., 0.01] {
            let rho = [0.6];
            let mut mom = [-48.0];
            let mut ene = [300000.0];
            let mut cell = Liner::new(0, 0.45, rho[0], 500., omega);
            let mut previous = 0.5 * mom[0] * mom[0] / rho[0];
            for _ in 0..2400 {
                cell.step(omega * dt, &rho, &mut mom, &mut ene);
                let stored = 0.5 * cell.mass * cell.velocity * cell.velocity;
                let kinetic = 0.5 * mom[0] * mom[0] / rho[0] + stored;
                assert!(kinetic <= previous + 1e-10);
                assert!((ene[0] + stored - 300000.0).abs() < 1e-7);
                assert!((mom[0] + cell.mass * cell.velocity + 48.0).abs() < 1e-9);
                previous = kinetic;
            }
            assert!((cell.velocity - mom[0] / rho[0]).abs() < 1e-8);
            assert!(previous < 1900.0);
        }
    }
}
