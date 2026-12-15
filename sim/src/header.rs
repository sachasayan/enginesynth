//! Two-bank header radiation. Listening estimates for the two road V10s.
//! The outlets alone lose the difference between banks as well as the
//! attack of blowdown. Drive a separate short response at valve opening.
use crate::acoustics::Svf;
use std::f64::consts::PI;

#[derive(Default)]
pub(crate) struct Headers {
    modes: [Svf; 6],
    edge: f64,
    shell: f64,
    burst: f64,
    load: f64,
    bank_dc: f64,
    depression: f64,
    pumping: f64,
    valve: f64,
    bypass_modes: [Svf; 2],
}

impl Headers {
    // Sample the pressure deficit while the valve is just cracking open.
    // A final charged cylinder can still fire after the pedal is released.
    pub fn observe_opening(&mut self, cylinder: f64, port: f64, motoring: bool) {
        self.depression = if motoring {
            ((port - cylinder) / (0.8 * port.max(1.))).clamp(0., 1.)
        } else {
            0.
        };
    }

    // Shape each existing exhaust channel. A separate pulse resonator
    // introduced a conspicuous buzz as soon as the valve opened.
    pub fn bypass(&mut self, out: &mut [f64; 4], rpm: f64, threshold: f64, dt: f64) {
        // Ramp the acoustic contribution above the opening speed. Keep
        // the filters warm so crossing the threshold introduces no transient.
        let x = ((rpm - threshold) / 3000.).clamp(0., 1.);
        let target = x * x * (3. - 2. * x);
        self.valve += (1. - (-dt / 0.080).exp()) * (target - self.valve);
        let g = (PI * dt * 2650.).tan();
        for (sample, mode) in out[..2].iter_mut().zip(&mut self.bypass_modes) {
            let band = mode.bp(*sample, g, 0.72);
            *sample += self.valve * self.load * 0.85 * band;
        }
    }

    pub fn process(
        &mut self,
        out: &mut [f64; 4],
        pressure_difference: f64,
        opening: [f64; 2],
        gain: f64,
        dt: f64,
    ) {
        let fs = 1. / dt;
        let alpha = |tau: f64| 1. - (-dt / tau).exp();
        // A near and a more distant bank. Use the same pressure impulse
        // integral at every quality. The pressure at opening already
        // varies between cycles. Port and outlet turbulence stay upstream.
        let pulse = opening[0] + 0.45 * opening[1];
        let impulse = pulse * fs / 48000.;
        self.edge += alpha(0.00032) * (impulse - self.edge);
        self.shell += alpha(0.00020) * (self.edge - self.shell);
        self.burst += alpha(0.003) * (impulse - self.burst);
        // Ease the 220 Hz bank resonance under load when the silencer opens.
        // Use the preceding sample's valve and load state together.
        let bank_trim = self.valve * self.load * 0.78;
        self.load += alpha(0.045) * ((self.burst * 100.).min(1.) - self.load);

        // AC component of the pressure difference excites the two banks
        // even when their combined outlet signal cancels a firing order.
        let difference = pressure_difference / 20000.;
        self.bank_dc += alpha(0.0035) * (difference - self.bank_dc);
        let mut bank = 0.;
        let mut ring = 0.;
        for (i, (hz, q, weight)) in [
            (220., 1.3, 1.),
            (490., 1.7, 0.42),
            (1400., 1.5, 0.16),
            (400., 1.4, 0.55),
            (940., 1.9, 1.4),
            (1700., 1.5, 0.6),
        ]
        .into_iter()
        .enumerate()
        {
            let g = (PI * hz * dt).tan();
            if i < 3 {
                let level = if i == 0 { 1. - bank_trim } else { 1. };
                bank += level * weight * self.modes[i].bp(difference - self.bank_dc, g, 1. / q);
            } else {
                ring += weight * self.modes[i].bp(self.shell, g, 1. / q);
            }
        }
        // Under fuel cut the piston draws exhaust back through the valve.
        // Let the common outlet tone recede relative to the bank vibration.
        // The 80% pressure deficit for full effect, depth and time constants
        // are listening estimates. Recover quickly at the first firing.
        let tau = if self.depression > self.pumping {
            0.070
        } else {
            0.012
        };
        self.pumping += alpha(tau) * (self.depression - self.pumping);
        let direct = (0.52 + 0.36 * self.load) * (1. - 0.72 * self.pumping);
        let wall = (0.64 + 1.16 * self.load) * (2. * bank).tanh() + gain * 10. * ring;
        for channel in &mut out[..2] {
            *channel = direct * *channel + wall;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pumping_requires_unfired_reverse_pressure_and_recovers_smoothly() {
        for rate in [48000, 96000, 192000] {
            let mut h = Headers::default();
            let step = |h: &mut Headers| {
                let mut out = [1., -1., 2., 3.];
                h.process(&mut out, 0., [0.; 2], 1., 1. / rate as f64);
                assert_eq!(out[1], -out[0]);
                assert_eq!(out[2..], [2., 3.]);
                out[0]
            };
            h.observe_opening(2e4, 1e5, false);
            assert_eq!(step(&mut h), 0.52);
            h.observe_opening(2e5, 1e5, true);
            assert_eq!(step(&mut h), 0.52);
            h.observe_opening(2e4, 1e5, true);
            let mut previous = 0.52;
            for _ in 0..rate / 5 {
                let now = step(&mut h);
                assert!(now < previous && previous - now < 0.001);
                previous = now;
            }
            assert!((0.16..0.18).contains(&previous));
            h.observe_opening(2e5, 1e5, false);
            for _ in 0..rate / 10 {
                let now = step(&mut h);
                assert!(now > previous && now - previous < 0.001);
                previous = now;
            }
            assert!((0.519..0.52).contains(&previous));
        }
    }

    #[test]
    fn bypass_cannot_create_tone_from_silence_or_jump_at_threshold() {
        for rate in [48000, 96000, 192000] {
            let mut h = Headers {
                load: 1.,
                ..Headers::default()
            };
            let dt = 1. / rate as f64;
            let mut out = [0., 0., 2., 3.];
            for i in 0..rate / 4 {
                h.bypass(&mut out, 3000. + i as f64 * dt * 800., 3000., dt);
                assert_eq!(out, [0., 0., 2., 3.]);
            }
            assert!(h.valve < 0.015);
            for _ in 0..rate / 2 {
                out[0] = 1.;
                h.bypass(&mut out, 7000., 3000., dt);
                assert_eq!(out[1..], [0., 2., 3.]);
            }
            assert!(h.valve > 0.99);
            assert!((out[0] - 1.).abs() < 1e-9);
        }
    }

    #[test]
    fn outlet_level_alone_cannot_excite_header_noise() {
        for rate in [48000., 96000.] {
            let mut headers = Headers::default();
            for i in 0..4096 {
                let level = (i as f64 * 0.04).sin();
                let mut out = [level, 0., 0., 0.];
                headers.process(&mut out, 0., [0.; 2], 1., 1. / rate);
                // With no differential or opening impulse, the silent side
                // stays silent, even when the opposite tailpipe is loud.
                assert_eq!(out[1], 0.);
            }
        }
    }
}
