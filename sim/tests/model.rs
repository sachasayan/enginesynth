//! Cross-subsystem invariants. No golden audio samples or preset retuning.
use engsim::{
    boost::{Blower, BlowerGeom},
    engine::{Drive, Mode, System, Volume},
    gas::*,
    pipe::{Bc, End, Pipe, Sec},
    quality, spec,
};
use std::f64::consts::{PI, TAU};

const LIGHT: &str = "live48+W+m+r";

fn dyno(name: &str, solver: &str, rpm: f64) -> System {
    let mut s = System::build(&spec::preset(name).unwrap(), &quality(solver), 71);
    s.mode = Mode::Dyno;
    s.omega = rpm * PI / 30.;
    s.throttle_cmd = 1.;
    s
}

#[test]
fn stiff_exchange_reaches_pressure_balance_without_reversing_it() {
    let (va, vb, t, dp) = (0.002, 0.0008, 470., 5000.);
    let dm = exchange_mass(1., dp, t, va, vb);
    let de = dm * CP * t;
    assert!((dp - GM1 * de * (1. / va + 1. / vb)).abs() < 1e-8);
    assert_eq!(exchange_mass(dm / 3., dp, t, va, vb), dm / 3.);
}

#[test]
fn charge_and_work_converge_under_live_rate_doubling() {
    for (name, rpm) in [("i4", 6300.), ("v10_f1", 12900.)] {
        let measure = |solver| {
            let mut s = dyno(name, solver, rpm);
            let cycle = 120. / rpm / s.dt;
            for i in 0..(cycle * 24.).round() as usize {
                if i == (cycle * 12.).round() as usize {
                    s.reset_stats();
                }
                s.advance();
            }
            let t = &s.stats;
            (
                t.air / t.angle,
                (t.work - t.fric_work - t.drive_work) / t.angle,
            )
        };
        let (a, w) = measure(LIGHT);
        let (b, v) = measure("live96+W+m+r");
        assert!(
            (a / b - 1.).abs() < 0.05 && (w / v - 1.).abs() < 0.06,
            "{name} {a} {b} {w} {v}"
        );
    }
}

#[test]
fn muting_microphones_cannot_change_the_engine() {
    let mut a = dyno("i4", LIGHT, 3600.);
    let mut b = dyno("i4", LIGHT, 3600.);
    b.sources.retain(|s| s.stem == 1);
    assert!(b.sources.len() < a.sources.len());
    for _ in 0..9600 {
        a.advance();
        b.advance();
        assert_eq!(a.torque, b.torque);
    }
}

#[test]
fn shared_two_stroke_throttle_feeds_the_crankcase() {
    let mut spec = spec::preset("twostroke_250").unwrap();
    spec.itb = false;
    let measure = |cmd| {
        let mut s = System::build(&spec, &quality(LIGHT), 71);
        s.mode = Mode::Dyno;
        s.omega = 6300. * PI / 30.;
        s.throttle_cmd = cmd;
        assert!(s
            .pipes
            .iter()
            .any(|p| p.kind == "runner" && p.wave.is_none()));
        for _ in 0..14400 {
            s.advance();
        }
        s.reset_stats();
        let mut air = 0.;
        for _ in 0..9600 {
            s.advance();
            air += s.orifs[0].mdot * s.dt;
        }
        assert!(air > 0. && (s.stats.cc_in / air - 1.).abs() < 0.03);
        air
    };
    assert!(measure(1.) > 2. * measure(0.1));
}

#[test]
fn two_lobe_pockets_deliver_air_and_conserve_mass() {
    for kind_screw in [false, true] {
        let mut b = Blower::new(
            0,
            1,
            &BlowerGeom {
                kind_screw,
                displacement: 0.002,
                ratio: 1.,
                rotors: 2,
                lobes: 2,
                helix_deg: 160.,
                vi: 1.5,
                carry: 0.04,
                a_port: 0.004,
                a_leak: 0.,
                mech_eff: 0.9,
                drag: 0.,
            },
        );
        let mut vols = [Volume::new("in", 1., T_ATM), Volume::new("out", 1., T_ATM)];
        let initial = vols[0].m + vols[1].m + b.held().0;
        let dth = TAU / 960.;
        for i in 0..3840 {
            let theta = i as f64 * dth;
            let (inlet, outlet) = b.ports_at(theta % TAU);
            assert_eq!(inlet * outlet, 0.);
            assert!(b.step(&mut vols, theta, dth, 1. / 48000.).is_finite());
            for v in &mut vols {
                v.apply();
            }
        }
        assert!(b.m_out > 0.004);
        assert!((vols[0].m + vols[1].m + b.held().0 - initial).abs() < 1e-11);
    }
}

#[test]
fn grid_and_characteristics_damp_a_short_open_tube() {
    let decay = |wave| {
        let mut p = Pipe::new(
            "tube",
            "tube",
            &[Sec {
                len: 0.5,
                d0: 0.04,
                d1: 0.04,
                fric: 0.,
            }],
            0.008,
            End::Closed,
            End::Ambient,
            T_ATM,
            T_ATM,
        );
        if wave {
            p.make_wave();
        }
        let mut early = 0.;
        let mut late = 0.;
        for i in 0..57600 {
            let bc = if i < 192 {
                Bc::Res {
                    p0: P_ATM + 200.,
                    rho0: RHO_ATM,
                }
            } else {
                Bc::Open
            };
            p.step(1. / 192000., Bc::Closed, bc);
            let energy = (p.prim(0).p - P_ATM).powi(2);
            if (19200..28800).contains(&i) {
                early += energy;
            }
            if i >= 48000 {
                late += energy;
            }
        }
        (late / early).sqrt()
    };
    let (grid, wave) = (decay(false), decay(true));
    assert!(
        (0.2..0.5).contains(&grid) && (grid - wave).abs() < 0.08,
        "{grid} {wave}"
    );
}

#[test]
fn clutch_accounts_for_energy_in_both_directions() {
    let n = "gm_ls9";
    for up in [true, false] {
        let sp = spec::preset(n).unwrap();
        let q = quality("live48+W+m+r");
        let mut s = System::build(&sp, &q, 71);
        s.omega = sp.redline * (if up { 0.85 } else { 0.45 }) * PI / 30.;
        s.mode = Mode::Dyno;
        s.throttle_cmd = 0.;
        for _ in 0..12000 {
            s.advance();
        }
        let mut d = Drive::for_engine(&sp, if up { 0 } else { 1 }, s.omega);
        let v = d.v;
        let w = s.omega;
        d.gear = if up { 1 } else { 0 };
        d.shifting = d.shift_time;
        s.mode = Mode::Drive(d);
        s.reset_stats();
        let mut loss = 0.;
        let mut prev = w;
        while let Mode::Drive(d) = &s.mode {
            if d.shifting <= 0. {
                break;
            }
            let force = 0.6 * d.cda * d.v * d.v + d.mass * 9.81 * 0.012;
            loss += force * (d.v - 0.5 * s.dt * force / d.mass) * s.dt;
            prev = s.omega;
            s.advance();
        }
        let Mode::Drive(d) = &s.mode else {
            unreachable!()
        };
        let rotor = 0.5 * sp.inertia * (s.omega.powi(2) - w * w);
        let vehicle = 0.5 * d.mass * (d.v * d.v - v * v);
        let work = s.stats.work - s.stats.drive_work - s.stats.fric_work;
        let residual = rotor + vehicle + loss - work;
        let heat = s.stats.sync_heat;
        let error = residual + heat;

        assert!(heat > 0. && error.abs() < 1e-5, "{heat} {error}");
        assert!((s.omega - prev).abs() < 0.1);
        assert!((s.omega - d.v * d.gears[d.gear] * d.final_drive / d.wheel_r).abs() < 1e-7);
    }
}

#[test]
fn outlet_accounts_for_mass_when_the_tail_draws_air_back_in() {
    // After fuel cut, reverse pulses admit cold air at one end and hot
    // gas at the other. Every gram must either leave or remain in storage.
    let mut s = dyno("i4", LIGHT, 6300.);
    let outlet = s.pipes.iter().position(|p| p.kind == "outlet").unwrap();
    let mut stored = 0.;
    let mut admitted = 0.;
    let mut reversed = 0.;
    for i in 0..40800 {
        s.throttle_cmd = 0.95 * ((21120. - i as f64) / 1920.).clamp(0., 1.);
        if i == 31200 {
            s.pipes[outlet].refresh_cells();
            stored = s.pipes[outlet].mass();
        }
        s.advance();
        if i >= 31200 {
            let p = &s.pipes[outlet];
            admitted -= s.dt * (p.out_l.mdot + p.out_r.mdot);
            reversed += s.dt * (-p.out_r.mdot).max(0.);
        }
    }
    s.pipes[outlet].refresh_cells();
    let residual = s.pipes[outlet].mass() - stored - admitted;
    assert!(reversed > 1e-5);
    assert!(residual.abs() < 1e-10, "unaccounted mass {residual} kg");
}

#[test]
fn no_sustained_exhaust_surge_on_inline_four_lift() {
    for q in [LIGHT, "live96+W+m+r"] {
        let mut s = dyno("i4", q, 6300.);
        let mut open = 0.;
        let mut lift = 0.;
        for i in 0..(0.85 / s.dt).round() as usize {
            let t = i as f64 * s.dt;
            s.throttle_cmd = 0.95 * ((0.44 - t) / 0.04).clamp(0., 1.);
            let x = s.advance();
            let power = x[0] * x[0] + x[1] * x[1];
            if (0.2..0.4).contains(&t) {
                open += power;
            }
            if t >= 0.65 {
                lift += power;
            }
        }
        let rise = 10. * (lift / open).log10();
        assert!(
            open > 0. && lift > 0. && rise < 3.,
            "{q} exhaust change {rise} dB"
        );
    }
}

#[test]
fn merged_exhaust_conserves_mass_upstream_of_the_outlet() {
    let mut s = dyno("buick_231_oddfire", LIGHT, 3300.);
    let branches: Vec<_> = s
        .pipes
        .iter()
        .enumerate()
        .filter_map(|(i, p)| (p.kind == "secondary").then_some(i))
        .collect();
    assert_eq!(branches.len(), 2);
    for _ in 0..12000 {
        s.advance();
    }
    s.throttle_cmd = 0.;
    let mut expected: Vec<_> = branches
        .iter()
        .map(|&j| {
            s.pipes[j].refresh_cells();
            s.pipes[j].mass()
        })
        .collect();
    for _ in 0..12000 {
        s.advance();
        for (m, &j) in expected.iter_mut().zip(&branches) {
            let p = &s.pipes[j];
            *m -= s.dt * (p.out_l.mdot + p.out_r.mdot);
        }
    }
    for (m, j) in expected.into_iter().zip(branches) {
        let p = &mut s.pipes[j];
        p.refresh_cells();
        assert!(
            (m - p.mass()).abs() < 1e-10,
            "{} lost {} kg",
            p.name,
            m - p.mass()
        );
    }
}

#[test]
fn progressive_clutch_uses_pedal_and_load_without_creeping_at_idle() {
    // Run from rest in Drive. The LS9 used to jump to ~3850 rpm and hold
    // there even at a quarter pedal. A small bike exercises the same path.
    for name in ["gm_ls9", "ducati_1098_testastretta"] {
        let sp = spec::preset(name).unwrap();
        let mut s = System::build(&sp, &quality(LIGHT), 71);
        let mut d = Drive::for_engine(&sp, 0, 0.);
        d.locked = false;
        s.mode = Mode::Drive(d);
        for _ in 0..48000 {
            s.advance();
        }
        assert!(matches!(&s.mode, Mode::Drive(d) if !d.locked && d.v == 0.));

        s.throttle_cmd = 0.25;
        let mut locks = 0;
        for _ in 0..96000 {
            let Mode::Drive(d) = &s.mode else { unreachable!() };
            let locked = d.locked;
            let before = s.rpm();
            s.advance();
            let Mode::Drive(d) = &s.mode else { unreachable!() };
            assert!(s.rpm().is_finite() && s.rpm() > 0.6 * sp.idle, "{name} stalled");
            if !locked {
                assert!(s.rpm() < 0.5 * sp.redline, "{name} flared before lock");
                if d.locked {
                    locks += 1;
                    assert!((s.rpm() - before).abs() < 5., "{name} snapped into lock");
                }
            }
        }
        assert_eq!(locks, 1, "{name}");
        assert!(matches!(&s.mode, Mode::Drive(d) if d.locked && d.v > 3.));
    }
}

#[test]
fn secondary_paths_follow_workshop_length_and_validate_groups() {
    let mut s = spec::preset("porsche_911_77_rs").unwrap();
    s.secondary_len *= 1.1;
    let engine = System::build(&s, &quality(LIGHT), 71);
    let branches: Vec<_> = engine.pipes.iter().filter(|p| p.kind == "secondary").collect();
    assert_eq!(branches.len(), 2);
    assert_eq!(engine.pipes.iter().filter(|p| p.kind == "outlet").count(), 1);
    assert!(branches[0].len < branches[1].len);
    for (g, pipe) in branches.iter().enumerate() {
        assert!((pipe.len - s.secondary_len * s.secondary_len_scale[g]).abs() < 1e-9);
    }
    s.secondary_len_scale.clear();
    assert_eq!(s.secondary_length(1), s.secondary_len);
    for invalid in [vec![1.0], vec![0.0, 1.0], vec![1.0, f64::NAN]] {
        s.secondary_len_scale = invalid;
        assert!(s.clone().finish().is_err());
    }
}

#[test]
fn mechanical_gains_preserve_gas_audio_and_random_sequences() {
    let mut stock = dyno("honda_f20c", LIGHT, 3330.);
    let mut unity = dyno("honda_f20c", LIGHT, 3330.);
    for key in ["mechanical_noise_gain", "valve_tick_gain"] {
        for invalid in [-0.01, 4.1] {
            assert!(spec::preset("honda_f20c").unwrap()
                .with_overrides(&serde_json::json!({(key): invalid})).is_err());
        }
    }
    unity.spec.mechanical_noise_gain = 1.;
    unity.spec.valve_tick_gain = 1.;
    stock.throttle_cmd = 0.1;
    unity.throttle_cmd = 0.1;
    let mut energy = [0.; 2];
    for _ in 0..12000 {
        let a = stock.advance();
        let b = unity.advance();
        assert_eq!(a[..3], b[..3]);
        energy[0] += a[3] * a[3];
        energy[1] += b[3] * b[3];
    }
    assert!(energy[0] > 0. && energy[0] < energy[1]);
    stock.spec.mechanical_noise_gain = 1.;
    stock.spec.valve_tick_gain = 1.;
    for _ in 0..2048 {
        assert_eq!(stock.advance(), unity.advance());
    }
}

#[test]
fn header_sound_tracks_valves_without_changing_engine_state() {
    for name in ["lexus_1lr_gue", "porsche_carrera_gt_v10"] {
        let mut voiced = dyno(name, LIGHT, 4800.);
        let mut spec = spec::preset(name).unwrap();
        spec.header_blowdown_gain = 0.;
        let mut standard = System::build(&spec, &quality(LIGHT), 71);
        standard.mode = Mode::Dyno;
        standard.omega = voiced.omega;
        standard.throttle_cmd = 1.;
        let mut difference = 0.;
        for i in 0..12000 {
            if i == 6000 {
                voiced.throttle_cmd = 0.;
                standard.throttle_cmd = 0.;
            }
            let a = voiced.advance();
            let b = standard.advance();
            assert_eq!(voiced.torque, standard.torque);
            assert_eq!(a[2..], b[2..]);
            assert!(a.iter().all(|v| v.is_finite()));
            difference += (a[0] - b[0]).abs();
        }
        assert!(difference > 1.);
    }
}

#[test]
fn lfa_bypass_only_changes_exhaust_above_the_threshold() {
    let spec = spec::preset("lexus_1lr_gue").unwrap();
    assert_eq!(spec.muffler_bypass_rpm, 3000.);
    assert!(spec.clone().with_overrides(&serde_json::json!({"muffler_bypass_rpm": -1.})).is_err());
    let mut on = System::build(&spec, &quality(LIGHT), 71);
    let mut closed = spec;
    closed.muffler_bypass_rpm = 0.;
    let mut off = System::build(&closed, &quality(LIGHT), 71);
    for sys in [&mut on, &mut off] {
        sys.mode = Mode::Dyno;
        sys.throttle_cmd = 1.;
    }
    for rpm in [2500., 6500.] {
        on.omega = rpm * std::f64::consts::PI / 30.;
        off.omega = on.omega;
        let mut difference = 0.;
        for _ in 0..9600 {
            let a = on.advance();
            let b = off.advance();
            assert_eq!(on.torque, off.torque);
            assert_eq!(a[2..], b[2..]);
            difference += (a[0] - b[0]).abs();
        }
        if rpm < 3000. {
            assert_eq!(difference, 0.);
        } else {
            assert!(difference > 1.);
        }
    }
}

#[test]
fn lfa_tank_changes_intake_only() {
    let spec = spec::preset("lexus_1lr_gue").unwrap();
    assert!(spec.lfa_intake);
    assert!(spec.clone().with_overrides(&serde_json::json!({"itb": false})).is_err());
    let mut bare = spec.clone();
    bare.lfa_intake = false;
    for level in [LIGHT, "live96+W+m+r"] {
        let mut on = System::build(&spec, &quality(level), 71);
        let mut off = System::build(&bare, &quality(level), 71);
        for sys in [&mut on, &mut off] {
            sys.mode = Mode::Dyno;
            sys.omega = 6000. * std::f64::consts::PI / 30.;
            sys.throttle_cmd = 1.;
        }
        let mut difference = 0.;
        for i in 0..16000 {
            if i == 10000 {
                on.throttle_cmd = 0.;
                off.throttle_cmd = 0.;
            }
            let a = on.advance();
            let b = off.advance();
            assert_eq!(on.torque, off.torque);
            assert_eq!(a[..2], b[..2]);
            assert_eq!(a[3], b[3]);
            assert!(a[2].is_finite());
            difference += (a[2] - b[2]).abs();
        }
        assert!(difference > 1.);
    }
}
