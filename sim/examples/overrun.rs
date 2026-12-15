//! Sample cylinder 1 at exhaust opening. See docs/listening.md for units and commands.
use engsim::{
    audio,
    engine::{Mode, System},
    quality, spec,
};
use std::{f64::consts::PI, io::Write, path::Path};

fn main() {
    let a: Vec<_> = std::env::args().collect();
    assert!(
        a.len() == 4 && matches!(a[2].as_str(), "free" | "sweep"),
        "overrun engine (free|sweep) output-stem"
    );
    let name = &a[1];
    let spec = spec::preset(name).unwrap();
    assert!(!spec.is_two_stroke() && spec.kind != "rotary");
    let mut s = System::build(&spec, &quality("live48+W+m+r"), 0x9E3779B97F4A7C15);
    let free = a[2] == "free";
    s.mode = if free { Mode::Free } else { Mode::Dyno };
    let path = Path::new(&a[3]);
    let mut csv =
        std::io::BufWriter::new(std::fs::File::create(path.with_extension("csv")).unwrap());
    writeln!(csv, "t,rpm,cut,area,fire,pressure,port,fresh,flow").unwrap();
    let mut sound = vec![];
    let peak = (spec.redline * 0.89).min(7600.);
    let mut prev = 0.;
    let outlet = s.pipes.iter().position(|p| p.kind == "outlet").unwrap();
    for i in 0..48000 * 5 {
        let t = i as f64 / 48000. - 0.6;
        let ramp = |a: f64, b: f64| ((t - a) / (b - a)).clamp(0., 1.);
        if free {
            s.throttle_cmd = if (0.6..0.94).contains(&t) { 0.63 } else { 0. };
        } else {
            s.throttle_cmd = 0.16 + 0.84 * ramp(0.32, 0.40) - ramp(2.45, 2.49);
            let rpm = 2300. + (peak - 2300.) * (ramp(0.36, 2.46) - ramp(2.50, 4.30));
            s.omega = rpm * PI / 30.;
        }
        let [l, r, _, _] = s.advance();
        let c = &s.cyls[0];
        if c.lift_ex > 0. && prev == 0. {
            writeln!(
                csv,
                "{},{},{},{},{},{},{},{},{}",
                t,
                s.rpm(),
                s.fuel_cut as u8,
                s.throttle_eff,
                c.fired as u8,
                c.p() / 1e5,
                s.pipes[c.ex_pipe].prim(0).p / 1e5,
                c.m_fresh * 1e6,
                s.pipes[outlet].out_r.q
            )
            .unwrap();
        }
        prev = c.lift_ex;
        if t >= 0. {
            sound.extend([l as f32, r as f32]);
        }
    }
    audio::write_wav_f32(&path.with_extension("wav"), 2, 48000, &sound).unwrap();
}
