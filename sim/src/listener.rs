//! Approximate listener positions at 48 kHz. The four inputs are the two
//! exhaust channels, intake and block. All taps stay warm during switching.
const HISTORY: usize = 512;

pub struct Listener {
    history: Box<[[f64; 4]]>,
    pos: usize,
    filtered: [[f64; 4]; 3],
    weights: [f64; 4],
    target: usize,
    cabin_duct: Option<crate::acoustics::Svf>,
}

// Relative propagation delay (samples), pressure gain including shielding,
// one-pole low-pass coefficient. 140 samples is about one metre in air.
// These are generic listening perspectives, not measured vehicle geometry.
const PATHS: [[(usize, f64, f64); 4]; 3] = [
    [
        (0, 1., 0.92),
        (0, 1., 0.92),
        (420, 0.13, 0.25),
        (406, 0.16, 0.21),
    ],
    [
        (350, 0.24, 0.22),
        (350, 0.24, 0.22),
        (0, 0.95, 0.93),
        (28, 1.25, 0.84),
    ],
    [
        (238, 0.42, 0.095),
        (238, 0.42, 0.095),
        (42, 0.32, 0.17),
        (0, 0.65, 0.28),
    ],
];

impl Default for Listener {
    fn default() -> Self {
        Self {
            history: vec![[0.; 4]; HISTORY].into_boxed_slice(),
            pos: 0,
            filtered: [[0.; 4]; 3],
            weights: [1., 0., 0., 0.],
            target: 0,
            cabin_duct: None,
        }
    }
}

impl Listener {
    pub fn with_intake_duct(enabled: bool) -> Self {
        Self {
            cabin_duct: enabled.then(crate::acoustics::Svf::default),
            ..Self::default()
        }
    }

    pub fn select(&mut self, index: usize) {
        if index < self.weights.len() {
            self.target = index;
        }
    }

    pub fn process(&mut self, input: [f64; 4]) -> [f64; 2] {
        self.history[self.pos] = input;
        // Smooth the mix, never sweep the delay (which would pitch-shift the engine).
        for (i, weight) in self.weights.iter_mut().enumerate() {
            let goal = if self.target == i { 1. } else { 0. };
            *weight += (goal - *weight) / 480.;
        }
        let centre = 0.707 * (0.65 * input[2] + input[3]);
        let mut out = [
            (input[0] + centre) * self.weights[0],
            (input[1] + centre) * self.weights[0],
        ];
        for (i, paths) in PATHS.iter().enumerate() {
            let f = &mut self.filtered[i];
            for (c, &(delay, gain, alpha)) in paths.iter().enumerate() {
                let tap = |d: usize| self.history[(self.pos + HISTORY - d) % HISTORY][c];
                // Short ground bounce on the two exterior paths.
                let reflected = if i < 2 { 0.21 * tap(delay + 56) } else { 0. };
                f[c] += alpha * (gain * (tap(delay) + reflected) - f[c]);
            }
            for c in 0..2 {
                out[c] += self.weights[i + 1] * (f[c] + f[2] + f[3]);
            }
        }
        if let Some(duct) = &mut self.cabin_duct {
            // Yamaha's 500 Hz side duct. Keep it warm across position changes.
            // Use the cabin intake arrival time for both paths to avoid
            // cancelling the main duct as the firing frequency sweeps.
            let intake = self.history[(self.pos + HISTORY - PATHS[2][2].0) % HISTORY][2];
            let side = duct.bp(intake, (std::f64::consts::PI * 500. / 48000.).tan(), 0.55);
            for channel in &mut out {
                *channel += self.weights[3] * (0.105 * intake + 0.14 * side);
            }
        }
        self.pos = (self.pos + 1) % HISTORY;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intake_duct_only_reaches_the_cabin() {
        let mut plain = Listener::default();
        let mut duct = Listener::with_intake_duct(true);
        for position in [0, 1, 2, 3] {
            plain.select(position);
            duct.select(position);
            let mut delta = 0.;
            for i in 0..9600 {
                let signal = (std::f64::consts::TAU * i as f64 / 96.).sin();
                let frame = [0., 0., signal, 0.];
                delta += (plain.process(frame)[0] - duct.process(frame)[0]).abs();
            }
            if position == 3 {
                assert!(delta > 100.);
            } else {
                assert_eq!(delta, 0.);
            }
        }
    }

    #[test]
    fn rear_shields_and_delays_intake() {
        let mut listener = Listener::default();
        listener.select(1);
        for _ in 0..24000 {
            listener.process([0.; 4]);
        }
        for t in 0..500 {
            let [l, r] = listener.process([0., 0., if t == 0 { 1. } else { 0. }, 0.]);
            assert_eq!(l, r);
            if t < 420 {
                assert!(l.abs() < 1e-12);
            } else if t == 420 {
                assert!((l - 0.13 * 0.25).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn rapid_changes_keep_paths_warm_and_weights_normalized() {
        let mut listener = Listener::default();
        let mut prev = 1.;
        for t in 0..12000 {
            if t > 512 && t % 137 == 0 {
                listener.select((t / 137) % 4);
            }
            let [l, _] = listener.process([1., 1., 0., 0.]);
            assert!((l - prev).abs() < 0.003);
            assert!((listener.weights.iter().sum::<f64>() - 1.).abs() < 1e-10);
            prev = l;
        }
    }
}
