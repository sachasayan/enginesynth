//! Excitation at the exhaust port and losses in a packed chamber.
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
        // SplitMix64 finalizer. Distinct streams without taking random numbers
        // from combustion or tying other chambers to this valve's open time.
        let mut z = seed.wrapping_add(0x9e3779b97f4a7c15_u64.wrapping_mul(chamber as u64 + 1));
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        Self {
            rng: Rng((z ^ (z >> 31)).max(1)),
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
}

/// High-frequency amplitude loss in the reference lined chamber.
pub const MUFFLER_ABSORB: f64 = 0.2;
/// Packing corner frequency (Hz).
pub const MUFFLER_ABSORB_HZ: f64 = 600.0;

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

#[cfg(test)]
mod tests {
    use super::*;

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
