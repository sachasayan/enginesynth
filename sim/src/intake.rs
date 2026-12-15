//! Acoustic radiation of the LFA surge tank. Only the fluctuating flow
//! through the individual throttles drives the modes. See docs/listening.md.
use crate::acoustics::Svf;
use std::f64::consts::PI;

#[derive(Default)]
pub(crate) struct SurgeTank {
    modes: [Svf; 8],
}

impl SurgeTank {
    /// Correction to the open-trumpet mix. Symmetric modes respond to
    /// combined flow, antisymmetric modes to the imbalance between banks.
    pub fn correction(&mut self, banks: [f64; 2], dt: f64) -> f64 {
        let sum = banks[0] + banks[1];
        let difference = banks[0] - banks[1];
        let g = |hz: f64| (PI * dt * hz).tan();
        // Fixed, damped responses. The order sweep comes from the runners.
        let mut response = -0.55 * sum;
        for (mode, (hz, q, level)) in self.modes[..4].iter_mut().zip([
            (275., 1.85, 0.64),
            (470., 2.45, 0.46),
            (620., 2.7, 0.29),
            (1220., 1.7, 0.6),
        ]) {
            response += level * mode.bp(sum, g(hz), 1. / q);
        }
        // Limit the contribution of the strong half-order at high speed.
        let edge = self.modes[5].bp(difference, g(1900.), 1.);
        let upper = self.modes[7].bp(sum, g(2200.), 0.56);
        response
            + 1.55 * upper
            + 0.045 * self.modes[4].bp(difference, g(315.), 0.55)
            + 0.84 * self.modes[6].bp(edge, g(2200.), 0.5)
    }
}
