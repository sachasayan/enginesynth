//! Phase-average two crank revolutions at fixed RPM. See docs/listening.md.
use engsim::{
    audio,
    engine::{Mode, System},
    gas::{P_ATM, RHO_ATM},
    quality, spec,
};
use std::{f64::consts::PI, path::Path};

fn capture(root: &Path, name: &str, variant: &str, rpm: Option<u32>, throttle: f64) {
    let mut spec = spec::preset(name).expect("unknown engine");
    assert!(!spec.is_two_stroke() && spec.kind != "rotary");
    let q = quality(match variant {
        "heavy" => "live96+W+m+r",
        "fine" => "final+W+m+r",
        "final" => "final",
        _ => "live48+W+m+r",
    });
    let rate = q.rate as usize;
    let run = rpm.map_or_else(
        || "sweep".to_string(),
        |speed| format!("{speed}-{throttle}"),
    );
    let path = root.join(format!("{name}-{variant}-{run}"));
    std::fs::create_dir_all(&path).unwrap();
    match variant {
        "no_header" => {
            assert!(spec.header_blowdown_gain > 0.);
            spec.header_blowdown_gain = 0.;
        }
        "small_collector" => spec.collector_vol *= 0.5,
        "straight" => {
            spec.muffler_d = spec.tail_d;
            spec.muffler_fric = 0.02;
        }
        "light" | "heavy" | "fine" | "final" | "outlet_k" | "primary_k" | "all_k" => (),
        "mesh1000" | "cross15" | "cross30" => (),
        _ => panic!("unknown variant {variant}"),
    }
    let mut s = System::build(&spec, &q, 0x9E3779B97F4A7C15);
    if let Some(v) = variant.strip_prefix("cross") {
        use engsim::{
            engine::{Orifice, VRef, Volume},
            pipe::End,
        };
        assert_eq!(spec.merge, "x");
        let i = s.vols.iter().position(|v| v.name == "merge").unwrap();
        let j = s.vols.len();
        s.vols[i] = Volume::new("merge", spec.collector_vol, 700.);
        s.vols.push(Volume::new("merge2", spec.collector_vol, 700.));
        for p in &mut s.pipes {
            if p.group == 1 {
                if p.kind == "outlet" {
                    p.left = End::Volume(j);
                }
                if p.kind == "secondary" {
                    p.right = End::Volume(j);
                }
            }
        }
        s.orifs.push(Orifice {
            a: VRef::Vol(i),
            b: VRef::Vol(j),
            area: PI / 4. * (v.parse::<f64>().unwrap() / 1000.).powi(2),
            throttle: false,
            mdot: 0.,
        });
    }
    // Rebuild only the outlet with the finer live spacing factor, keeping live radiation.
    if variant == "mesh1000" {
        use engsim::pipe::{Pipe, Sec};
        for p in &mut s.pipes {
            if p.kind != "outlet" {
                continue;
            }
            let mut secs = vec![Sec {
                len: p.len - spec.muffler_len - spec.tail_len,
                d0: p.dia[0],
                d1: p.dia[0],
                fric: 0.03,
            }];
            if spec.muffler_len > 0. {
                secs.push(Sec {
                    len: spec.muffler_len,
                    d0: spec.muffler_d,
                    d1: spec.muffler_d,
                    fric: spec.muffler_fric,
                });
            }
            secs.push(Sec {
                len: spec.tail_len,
                d0: spec.tail_d,
                d1: spec.tail_d.max(spec.tail_flare_d),
                fric: 0.03,
            });
            let mut new = Pipe::new(
                &p.name,
                "outlet",
                &secs,
                1000. / q.rate / q.matched_cfl,
                p.left,
                p.right,
                600.,
                560.,
            );
            new.rad_r.fast = q.rad_fast;
            new.group = p.group;
            *p = new;
        }
    }
    s.mode = Mode::Dyno;
    s.omega = rpm.unwrap_or(4800) as f64 * PI / 30.;
    s.throttle_cmd = throttle;
    for p in &mut s.pipes {
        if (variant == "outlet_k" && p.kind == "outlet")
            || (variant == "primary_k" && p.kind == "primary")
            || (variant == "all_k" && matches!(p.kind.as_str(), "primary" | "secondary" | "outlet"))
        {
            p.recon = 1;
        }
    }
    let Some(rpm) = rpm else {
        let mut sound = Vec::new();
        let peak = (spec.redline * 0.89).min(7600.);
        for i in 0..rate * 5 {
            let t = i as f64 / q.rate - 0.6;
            let ramp = |a: f64, b: f64| ((t - a) / (b - a)).clamp(0., 1.);
            let cmd = 0.16 + 0.84 * ramp(0.32, 0.40) - ramp(2.45, 2.49);
            let rpm = 2300. + (peak - 2300.) * (ramp(0.36, 2.46) - ramp(2.50, 4.30));
            s.omega = rpm * PI / 30.;
            s.throttle_cmd = cmd;
            let [l, r, _, _] = s.advance();
            if t >= 0. {
                sound.extend([l as f32, r as f32]);
            }
        }
        audio::write_wav_f32(&path.join("sweep.wav"), 2, rate as u32, &sound).unwrap();
        return;
    };
    assert!(rpm > 0 && (0.0..=1.).contains(&throttle));
    let cycle = rate * 120 / rpm as usize;
    assert_eq!(
        cycle * rpm as usize,
        rate * 120,
        "use an integral number of samples per cycle"
    );
    let warm = rate * 3 / 4;
    let cycles = 16;
    let primary = s.cyls[spec.groups[0][0]].ex_pipe;
    let secondary = s.pipes.iter().position(|p| p.kind == "secondary");
    let merge = s.vols.iter().position(|v| v.name == "merge");
    let outlet = s.pipes.iter().position(|p| p.kind == "outlet").unwrap();
    let pipe = &s.pipes[outlet];
    let cell = |dist: f64| ((dist / pipe.dx) as usize).min(pipe.n - 1);
    let end = pipe.len - spec.tail_len;
    let start = end - spec.muffler_len;
    let before = cell(start - 0.045);
    let after = cell(end + 0.045);
    let mut phase = vec![[0.; 12]; cycle];
    let mut sound = Vec::new();
    let mut prev = 0.;
    let mut torque = 0.;
    for i in 0..warm + cycles * cycle {
        let [l, r, _, _] = s.advance();
        let tip = &s.pipes[outlet];
        let flow = tip.out_r.q;
        let mic = RHO_ATM * (flow - prev) * q.rate / (4. * PI);
        prev = flow;
        if i < warm {
            continue;
        }
        torque += s.torque;
        let p = &s.pipes[primary];
        let taps = [
            p.prim(0).p - P_ATM,
            p.prim(p.n - 1).p - P_ATM,
            s.vols[s.collectors[0]].p() - P_ATM,
            secondary.map_or(0., |j| {
                let t = &s.pipes[j];
                t.prim(t.n - 1).p - P_ATM
            }),
            merge.map_or(0., |j| s.vols[j].p() - P_ATM),
            tip.prim(0).p - P_ATM,
            tip.prim(before).p - P_ATM,
            tip.prim(after).p - P_ATM,
            flow,
            mic,
            l,
            r,
        ];
        for (a, v) in phase[(i - warm) % cycle].iter_mut().zip(taps) {
            assert!(v.is_finite());
            *a += v / cycles as f64;
        }
        sound.extend([l as f32, r as f32]);
    }
    let meta = serde_json::json!({"engine":name,"variant":variant,"rpm":rpm,"throttle":throttle,
       "rate":rate,"cycles":cycles,"outlet_cells":s.pipes[outlet].n,
       "muffler_length":spec.muffler_len,"torque":torque/(cycles*cycle) as f64,
       "stages":["valve","primary_end","collector","secondary_end","merge","outlet_in","before","after","flow","radiated","left","right"],
       "phase":phase});
    std::fs::write(path.join("trace.json"), meta.to_string()).unwrap();
    audio::write_wav_f32(&path.join("exhaust.wav"), 2, rate as u32, &sound).unwrap();
}

fn main() {
    let a: Vec<_> = std::env::args().collect();
    assert!(
        a.len() >= 5,
        "output-dir (rpm throttle | sweep) variants-csv engines..."
    );
    let (rpm, throttle, start) = if a[2] == "sweep" {
        (None, 1., 3)
    } else {
        (Some(a[2].parse().unwrap()), a[3].parse().unwrap(), 4)
    };
    assert!(a.len() > start + 1);
    let jobs: Vec<_> = a[start]
        .split(',')
        .flat_map(|v| a[start + 1..].iter().map(move |n| (n, v)))
        .collect();
    for batch in jobs.chunks(5) {
        std::thread::scope(|scope| {
            for &(name, v) in batch {
                let a = &a;
                scope.spawn(move || capture(Path::new(&a[1]), name, v, rpm, throttle));
            }
        });
    }
}
