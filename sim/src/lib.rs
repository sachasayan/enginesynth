//! engsim: engine sound from one-dimensional gas dynamics.
mod acoustics;
pub mod audio;
pub mod boost;
pub mod engine;
pub mod gas;
mod header;
mod intake;
mod listener;
mod listening_levels;
pub mod live;
pub mod pipe;
pub mod prof;
pub mod spec;
pub mod telemetry;
pub mod turbo;
pub mod wave;

use engine::{Mode, Quality, System};

pub fn quality(name: &str) -> Quality {
    try_quality(name).unwrap_or_else(|| try_quality("draft").unwrap())
}

/// A renderer should reject a misspelled quality instead of silently changing
/// the rate or pipe solver. Other callers retain the historical draft fallback.
pub fn try_quality(name: &str) -> Option<Quality> {
    let mut parts = name.split('+');
    let mut q = match parts.next()? {
        "final" => Quality { rate: 192_000.0, dx_ex: 0.008, dx_in: 0.005, matched_cfl: 0.0, recon: 0, wave: false, wave_runners: false, f32: false, fast_math: false, rad_fast: false },
        // grids matched to each pipe's gas, for real-time use
        "live96" => Quality { rate: 96_000.0, dx_ex: 0.0, dx_in: 0.0, matched_cfl: 0.88, recon: 0, wave: false, wave_runners: false, f32: false, fast_math: false, rad_fast: false },
        "live48" => Quality { rate: 48_000.0, dx_ex: 0.0, dx_in: 0.0, matched_cfl: 0.88, recon: 0, wave: false, wave_runners: false, f32: false, fast_math: false, rad_fast: false },
        "" | "draft" => Quality { rate: 96_000.0, dx_ex: 0.016, dx_in: 0.010, matched_cfl: 0.0, recon: 0, wave: false, wave_runners: false, f32: false, fast_math: false, rad_fast: false },
        // Experiment hook: m96c0.6 = matched grids at 96 kHz, CFL 0.6.
        base => {
            let (r, c) = base.strip_prefix('m')?.split_once('c')?;
            let rate = r.parse::<f64>().ok()? * 1000.0;
            let matched_cfl = c.parse::<f64>().ok()?;
            if !rate.is_finite() || rate <= 0.0 || !matched_cfl.is_finite() || matched_cfl <= 0.0 {
                return None;
            }
            Quality { rate, dx_ex: 0.0, dx_in: 0.0, matched_cfl, recon: 0, wave: false, wave_runners: false, f32: false, fast_math: false, rad_fast: false }
        }
    };
    for flag in parts {
        match flag {
            "f" => q.f32 = true,       // 32-bit grid fluxes, 64-bit state
            "m" => q.fast_math = true, // cheaper cylinder maths
            "r" => q.rad_fast = true,  // warm-start radiation solve
            "k" => q.recon = 1,        // third-order reconstruction
            "w" => q.wave = true,      // characteristics away from valves
            "W" => { q.wave = true; q.wave_runners = true; }
            _ => return None,
        }
    }
    Some(q)
}

/// Speed test callable from WebAssembly: run `samples` inner-rate steps of preset number
/// `engine` (index into spec::names()) at steady `rpm`, full throttle. Quality level:
/// 0 draft, 1 final, 2 live48, 3 live96, 4 live48+W, 5 live96+W. Returns a checksum.
#[no_mangle]
pub extern "C" fn wasm_bench(engine: u32, quality_level: u32, rpm: f64, samples: u32) -> f64 {
    let names = spec::names();
    let s = spec::preset(names[engine as usize % names.len()]).unwrap();
    let q = quality(["draft", "final", "live48", "live96", "live48+W", "live96+W"][quality_level as usize % 6]);
    let mut sys = System::build(&s, &q, 3);
    sys.mode = Mode::Dyno;
    sys.omega = rpm * std::f64::consts::PI / 30.0;
    sys.throttle_cmd = 1.0;
    let mut acc = 0.0;
    for _ in 0..samples {
        let o = sys.advance();
        acc += o[0].abs() + o[2].abs();
    }
    acc
}
