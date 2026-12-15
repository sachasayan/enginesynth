//! Reproducible listening screen for every stock engine. See docs/listening.md.
use engsim::{
    audio,
    live::{es_bake_hold, es_set_throttle, Live},
    spec,
};
use std::path::Path;

fn render(root: &Path, name: &str) {
    let spec = spec::preset(name).unwrap();
    let mut session = Live::new(&serde_json::json!({"engine":name}), 0, 0.).unwrap();
    let mut samples = Vec::new();
    let mut block = [0f32; 192];
    let low = (spec.idle * 1.35)
        .max(spec.redline * 0.28)
        .min(spec.redline * 0.65);
    let high = spec.redline * 0.91;
    for i in -175..1250 {
        let t = f64::from(i) / 500.;
        let rise = ((t - 0.4) / 1.15).clamp(0., 1.);
        let fall = ((t - 1.82) / 0.68).clamp(0., 1.);
        let rpm = low + (high - low) * (rise - fall);
        let throttle = if t < 0.35 {
            0.14
        } else if t < 1.78 {
            1.
        } else {
            0.
        };
        // Both calls borrow the live session only for this block.
        unsafe {
            assert!(es_bake_hold(&mut session, rpm));
            es_set_throttle(&mut session, throttle);
        }
        session.process(&mut block);
        assert!(
            block.iter().all(|x| x.is_finite() && x.abs() <= 1.),
            "{name} at {t}"
        );
        if i >= 0 {
            samples.extend_from_slice(&block);
        }
    }
    audio::write_wav_f32(&root.join(format!("{name}.wav")), 2, 48000, &samples).unwrap();
    println!("{name}");
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let root = Path::new(
        args.get(1)
            .expect("output folder followed by optional preset names"),
    );
    std::fs::create_dir_all(root).unwrap();
    let mut names = if args.len() > 2 {
        args[2..].iter().map(String::as_str).collect()
    } else {
        spec::names()
    };
    names.sort();
    let jobs = std::thread::available_parallelism().map_or(6, |n| n.get().min(8));
    let work = std::sync::Mutex::new(names);
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| loop {
                let Some(name) = work.lock().unwrap().pop() else {
                    break;
                };
                render(root, name);
            });
        }
    });
}
