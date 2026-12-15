# Listening tests

## Compare live builds

Save the original WebAssembly module before rebuilding. From the repository root, run the following with Node, FFmpeg and Python with NumPy and SciPy.

```sh
mkdir -p out.nosync/listener_review
cp live/engsim.wasm out.nosync/listener_review/original.wasm
sh tools/build_wasm.sh
node tools/listener_capture.mjs out.nosync/listener_review/original.wasm out.nosync/listener_review original
node tools/listener_capture.mjs live/engsim.wasm out.nosync/listener_review revised
python3 tools/listener_report.py out.nosync/listener_review out.nosync/listener_review/index.html
```

The original module for the first listener comparison is available with
`git show 27c5e65:live/engsim.wasm > out.nosync/listener_review/original.wasm`.
Both builds run four stock engines at 3,500 RPM. The command holds 10%, 100% and 10% throttle for three seconds each. The table measures the final second at each setting before any playback gain. The player matches integrated loudness across each comparison with one constant gain per take. Its WAV downloads include that gain and 10 ms fades at the boundaries.

## Refresh the stock reference table

Run this after changing stock presets or sound generation. The example measures the last half of a one-second simulated pull at fixed speed, using the light solver with a balanced mix before limiting and without the output decimator. The reference anchors playback gain across load and Workshop changes. It has no absolute SPL calibration.

```sh
cd sim
cargo run --release --target-dir target.nosync --example listening_levels > target-levels.tmp && mv target-levels.tmp src/listening_levels.rs
```

## Compare a recording

Use steady, equal-duration WAV excerpts at least one second long and sampled at 32 kHz or above. Match the engine, RPM, load, exhaust configuration and microphone location. Record these conditions with each take. Use a fixed microphone gain and disable automatic level control. For a four-stroke four-cylinder engine at 3,500 RPM, run

```sh
python3 tools/compare_recording.py recorded.wav simulated.wav --rpm 3500 --fires-per-rev 2
```

Positive differences indicate a higher simulated crest factor or more relative energy in that band. The tool averages power across channels and reports bands relative to total power from 30 Hz to 12 kHz. Firing windows extend ±2% or ±3 Hz, whichever is wider. RPM drift can move peaks outside these windows. Use the same analysis on separate light-load and full-load excerpts. This metric cannot establish absolute loudness or validate changing-speed runs.

## Honda F20C engine bay

[Tyler Riddle’s 2002 F20C recording](https://commons.wikimedia.org/wiki/File:2002-Honda-F20C.ogg) uses an Audio-Technica P735 in the engine bay. The [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) source is separate from the synthesized sound. The review trims, fades and adjusts the playback level of three excerpts. Keep the attribution and license with any copies.

The 71–73 s excerpt has a strong 111 Hz component and multiples at 222 and 333 Hz. Assuming two firings per revolution gives about 3,330 RPM. The 62–63 s and 91–92 s excerpts give additional checks near 2,850 and 3,900 RPM. Each is from the same recording. Actual torque, microphone response and vehicle modifications are unknown. A persistent 300 Hz component does not consistently track RPM.

At 3,330 RPM and 10% commanded throttle, isolated 4–8 kHz power in the simulated continuous mechanical layer exceeded valve impacts by about 5 dB and combustion bursts by about 20 dB. The preset scales continuous noise to 0.16 and valve impacts to 0.32 of their original pressures. These are listening estimates. The revised 4–8 kHz share is still high at light load. At full throttle, the 8–12 kHz share is already below the recorded value. Seek controlled load data before further attenuation.

To reproduce the listening comparison, build the current WebAssembly module and provide the original Commons Ogg file. Use Node, FFmpeg and Python with NumPy and SciPy.

```sh
node tools/f20c_capture.mjs out.nosync/f20c
python3 tools/f20c_report.py out.nosync/f20c out.nosync/recordings/2002-Honda-F20C.ogg
```

The default capture recreates the previous mechanical settings with unity overrides and holds the playback reference constant. To compare actual binaries, run the capture twice with the extra arguments `original path/to/previous.wasm` and `revised live/engsim.wasm`. The initial review used both binaries. Their stock reference pressures differ by about 0.001 dB.

## Listening notes for the road V10s and Hellcat

The listening study uses free revs in the Balanced position. Each pair starts with 1.6 seconds of warmup. Compare the two builds using identical commands, then use the real recordings as separate examples of timbre. Load, microphones, room sound and RPM vary between recordings. The original files remain outside the engine library.

- [Lexus LFA by Altair78](https://commons.wikimedia.org/wiki/File:Lexus_LFA_revving_1LR-GUE_%282009%29.ogg), 8–17 seconds, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). The revs have a sharp brassy onset and an audible room tail. The clean synthetic sweep on lift remains conspicuous. Avoid fitting the auto-show echo or the recording's peak distortion into the engine.
- [Porsche Carrera GT by MDS Sportcar](https://commons.wikimedia.org/wiki/File:Porsche_Carrera_GT_-_engine_and_exhaust_sound_%28YouTube_JwrOv5WzFCk%29.opus), 32–45 seconds, [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/). Short exterior blips have a low, pulsing undertone. The opening and closing music make the whole file unsuitable for spectral matching.
- [Challenger by Axepas12](https://commons.wikimedia.org/wiki/File:Launching_sound_Challenger.ogg), 0–6.54 seconds, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). Listen to the rumble and mechanical texture after the initial flare. The simulation starts running. This reference does not cover full boost.

The review excerpts are trimmed, level-adjusted and faded at each boundary. They retain their individual licenses.

### Acoustic changes

The LFA and Carrera GT use a separate path for two exhaust banks. Valve opening excites a short filtered burst proportional to positive cylinder-to-primary pressure difference. Differences in the two collector pressures drive a lower set of resonances. The near/far weighting, frequencies, gains and decay times are listening estimates. The pulse envelope smooths the contribution of the outlets as load changes. During listening tests, extra filtered noise tied to outlet amplitude continued to swell after lift, and a second noise source tied to valve opening added hiss during the blips. Both layers were removed. The header path now uses only the pressure signals and their filter history. The existing upstream turbulence model still runs. Neither the gas solver nor the crank receives feedback from these paths.

The Hellcat's twin-screw housing and gear tones now follow the bypass diaphragm and sensed boost. Internal compression still produces pressure impulses with the bypass open. Reducing their radiation under vacuum keeps the low-speed casing buzz from masking the exhaust. The separate bypass and airflow sounds continue. Check full-load pitch with `engsim boost whine dodge_hellcat_62 --rpms 3500 --secs 1 --quality live48+W+m+r`.

## Exhaust trace and listening study

Run these commands from the repository root with Cargo, NumPy, SciPy and FFmpeg available.
The example works on the native simulator. It leaves the live presets and WASM untouched.

```sh
cargo build --manifest-path sim/Cargo.toml --release --target-dir sim/target.nosync --example exhaust_trace
probe=sim/target.nosync/release/examples/exhaust_trace
out=out.nosync/exhaust-study
set -- lexus_1lr_gue porsche_carrera_gt_v10 v8_cross honda_f20c porsche_911_77_rs audi_sport_quattro_s1_e2 yamaha_r1_crossplane dodge_hellcat_62
"$probe" "$out" 4800 1 light,mesh1000,heavy,final,straight,small_collector,all_k "$@"
"$probe" "$out" sweep light,mesh1000,heavy "$@"
"$probe" "$out" 4800 1 cross15,cross30 lexus_1lr_gue
"$probe" "$out" sweep cross15,cross30 lexus_1lr_gue
"$probe" "$out" 4800 1 no_header lexus_1lr_gue porsche_carrera_gt_v10
"$probe" "$out" sweep no_header lexus_1lr_gue porsche_carrera_gt_v10
python3 tools/exhaust_study.py "$out"
```

Open `index.html` in the output directory. Each sweep contains only the stereo exhaust channels.
The prescribed speed removes torque as a source of timing differences. It also makes the glide
after lift more regular than a free rev. Playback gain is constant throughout each take.

At fixed speed, choose an RPM giving an integer number of samples per 720° cycle at each rate.
The probe saves the unaveraged exhaust audio and a phase average of 16 cycles in `trace.json`.
The average reduces random energy but retains any component synchronized with the crank.
Pressure taps are gauge pressure in Pa, flow is m³/s and radiated is the first tip's monopole
estimate at 1 m. Absent secondary pipes and merge volumes have zero-filled traces.
Local standing waves and the derivative used for radiation affect the ratios at individual taps.
Use the same tap across variants for numerical comparisons. The finest run changes multiple solver
settings. Only `mesh1000` isolates outlet grid spacing within Light.

The crossover and straight-section controls test sensitivity to geometry. Neither represents
measured hardware. The header bypass also disables the header model's load-dependent outlet gain.
When changing presets or the sweep law, regenerate all captures and update the firing-phase
calculation in `tools/exhaust_study.py` to match the example.

### V10 throttle lift

The LFA and Carrera GT sample the pressure difference at each exhaust opening. During fuel cut,
an unfired cylinder below port pressure draws gas back in. The audio model uses that deficit to
reduce the common exhaust contribution while retaining the separate bank response. A deficit
of 80% of port pressure gives the maximum reduction of 72% in amplitude. The time constants
are 70 ms to recede and 12 ms to recover. These are listening estimates. The cylinder gas
exchange, fuel delivery and torque calculations are unchanged.

For a native trace, run from the repository root with an existing output directory.

```sh
cargo run --manifest-path sim/Cargo.toml --release --target-dir sim/target.nosync --example overrun -- lexus_1lr_gue free out.nosync/lfa-free
```

Use `sweep` in place of `free` for the controlled exhaust-study trajectory. The free run uses
one direct throttle command from 0.60 to 0.94 s. Its initial conditions and control smoothing
differ from the browser listening test. Both modes write stereo exhaust audio and a CSV
sampled at cylinder 1 exhaust opening. Time is in seconds relative to the start of the WAV.
Negative times cover warmup. The two flags give fuel cut and cylinder firing. Area is effective
throttle fraction, pressures are absolute bar, fresh mass is in mg and first-tip flow is in m³/s.

### LFA acceleration and silencer bypass

For the sustained pull, listen to the [Pursuit Sound LFA preview](https://www.asoundeffect.com/sound-library/lexus-lfa/)
from 4.5 to 11.6 s. It gives a clearer picture of the build in upper harmonics than the auto-show
blips. The capture script approximates RPM at half-second intervals by treating the strongest
rising tone as five firing events per revolution. Throttle is assumed fully open. The microphone
positions in this particular mix and any processing are unknown. The report links to the preview
and contains only simulator audio.

[Lexus describes the two-stage silencer](https://media.lexus.co.uk/sounds-spectacular/) opening
above 3,000 RPM. The preset models this acoustically. The earlier pulse-driven bypass added a buzz around
2.2 s in the pull. The revision shapes each exhaust channel with a broad bandpass centered at
2.65 kHz. Its contribution rises smoothly over the next 3,000 RPM with 80 ms smoothing and
falls with the existing load envelope. On power the open path also reduces the weight of the
lowest bank resonance. The response, bank weighting and gains are estimates.
No bypass flow or associated torque change is simulated. The stock reference gain was recalibrated
at 65% redline. The LFA is the only stock preset enabling this path.

To reproduce the comparison, save the pre-change WASM as `out.nosync/transition/base.wasm` and run
from the repository root after building the revised module.

```sh
dir=out.nosync/transition
node tools/lfa_capture.mjs "$dir/base" "$dir/base.wasm"
node tools/lfa_capture.mjs "$dir/base-free" "$dir/base.wasm" free
node tools/lfa_capture.mjs "$dir/revised" live/engsim.wasm
node tools/lfa_capture.mjs "$dir/revised-free" live/engsim.wasm free
python3 tools/lfa_report.py "$dir"
```

### LFA intake and cabin duct

[Yamaha’s acoustic design notes](https://archive.yamaha.com/en/news_release/2009/20091021.html)
describe a resonant surge tank and a 500 Hz side duct to the cabin.
[Lexus](https://media.lexus.co.uk/sounds-spectacular/) describes the rise in induction pitch.
The model takes the time derivative of volume flow at the individual throttle mouths before
aerodynamic noise is added. It uses the sum and difference of the two bank signals to excite
damped modes. The intake pressure signal reaches all listening positions. The additional 500 Hz
path enters only the cabin mix. Weights, damping, arrival time and tank frequencies are estimates.
The gas solver still treats the throttles as drawing from ambient air, so tank backpressure and
changes to cylinder filling are outside this model.

The Pursuit Sound preview is a reference for the overall pull. It does not isolate the intake
or establish a calibrated cabin response. The comparison below uses only synthesized audio.
Save the previous browser build in the output directory as `base.wasm` before rebuilding.

```sh
dir=out.nosync/intake
for stem in base revised; do
  wasm="$dir/base.wasm"
  if [ "$stem" = revised ]; then wasm=live/engsim.wasm; fi
  node tools/lfa_capture.mjs "$dir/$stem" "$wasm"
  node tools/lfa_capture.mjs "$dir/$stem-cabin" "$wasm" cabin
  node tools/lfa_capture.mjs "$dir/$stem-free" "$wasm" free
done
python3 tools/lfa_report.py "$dir" --intake
```

## Whole-library listening check

Run the first capture on the original source tree, then rebuild and run the second
on the revised tree. Both use the native live renderer at Light quality in Balanced.
The output folders should contain the same stock presets. For a quick check, append
one or more engine names to either capture command. The report expects the full library.

```sh
dir=out.nosync/fleet
cargo run --manifest-path sim/Cargo.toml --release --target-dir sim/target.nosync --example fleet_audio -- "$dir/base"
# After changing the model
cargo run --manifest-path sim/Cargo.toml --release --target-dir sim/target.nosync --example fleet_audio -- "$dir/revised"
python3 tools/fleet_report.py "$dir"
```

Open `index.html` and keep the other HTML files and CSV beside it for navigation.
The player embeds the takes on each page. Identical renders share one take.
Listen for a knock at 0.35 s or 1.78 s, a wash of noise under power and abrupt
changes of timbre on the sweep. Each run uses 350 ms of warmup, then 14% throttle,
full throttle and closed throttle. RPM starts at the larger of 28% redline and
135% idle, capped at 65% redline. It climbs to 91% redline and returns.
The speed trace is prescribed. Free revs, gear changes, warm idle and alternate
listening positions need separate checks.

The CSV uses unadjusted stereo samples. Opening and lift are the maximum 5 ms RMS
in the first 40 ms of each event, in dB relative to the median 5 ms RMS during
0.55–1.60 s. The upper band is the share of power from 2 kHz up in Hann-windowed
50 ms blocks from 0.50–1.75 s. The last field gives the percentage of channel
samples above 90% of full scale in absolute value. Different firing patterns,
silencers and induction systems have different spectra. A flagged measurement
is a reason to listen and isolate the source before editing a preset.
