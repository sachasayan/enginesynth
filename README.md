# Engine Synthesizer

Engine Synthesizer makes engine sound by simulating the gas inside an engine. Its simulator, the Rust crate and command-line program in `sim/`, is called engsim. It plays no recordings. Each cylinder is a volume of gas with a moving piston; burning fuel releases heat; valves open and close; pressure waves travel, reflect and steepen in the intake and exhaust pipes; and the sound is computed from the changing flow out of the tailpipe and the intake, as it would be heard a metre away.

It runs as a command-line program, as a WebAssembly module in a browser (playable at <https://joeljohnson.com/enginesynth/>), and through an offline video renderer that draws the simulated engine with its pipes coloured by gas pressure.

The library holds 90 engines. Of these, 64 are modelled on real engines from public data and 26 are generic. There are 81 four-stroke piston engines, 5 two-strokes and 4 Wankel rotaries. Ten engines are supercharged or turbocharged, and 63 include their original vehicle for Drive. Run `engsim list` to see them all.

Contents: [How the sound is made](#how-the-sound-is-made) · [Code layout](#code-layout) · [Building and running](#building-and-running) · [Engine definitions](#engine-definitions) · [Accuracy against published figures](#accuracy-against-published-figures) · [Limitations](#limitations) · [Credits](#credits) · [License](#license)

## How the sound is made

This is an overview. [docs/physics.md](docs/physics.md) gives the equations and constants as the code implements them.

### Gas and pipes

- **One ideal gas** with γ = 4/3 and R = 287 J/(kg K). The value of γ sits between cold air and burned gas, and it turns every isentropic exponent into a whole number or a power of two, so the gas relations need no `pow` calls.
- **Pipes on a grid.** Each intake and exhaust pipe can be solved as quasi-one-dimensional compressible flow with varying cross-section: a finite-volume scheme with second-order MUSCL-Hancock reconstruction, HLLC fluxes, Darcy wall friction and wall heat transfer from the Reynolds analogy. Three relaxation modes approximate the viscous and thermal boundary loss at the pipe wall. Waves travel at area changes and open ends, steepen and interfere because the equations make them do so.
- **Pipes along characteristics** (the `+W` quality levels). A uniform pipe of gas at one entropy carries two Riemann variables unchanged along its characteristics, so it can be solved as two delay lines with no cells. Each sample's delay follows from its own wave speed, so waves still steepen; where samples would overtake, their arrival times are merged into a shock. Viscous and thermal boundary-layer loss is Kirchhoff's wide-tube law. These pipes are faster and sharper than the grid, but carry one entropy per pipe, so the exhaust stays on the conservative grid through the collectors, merge branches and tip. This lets cool air enter the tailpipe while hot gas is still moving through the header.
- **Open ends** radiate through Flanagan's resistance-and-inductance radiation load. Each opening to the air is a monopole source: the pressure at the microphone is ρ₀ · dQ/dt / (4πr), where Q is the volume flow out of the opening and r is 1 m.

### Cylinders

- **Zero-dimensional cylinders.** Each cylinder is one zone of gas. Slider-crank kinematics set its volume; compression and expansion are isentropic within a step; the work goes to the crank.
- **Valves** are compressible orifices on the valve curtain area, with lift following a smooth curve placed to reproduce the published cam events where those exist. Each valve exchanges gas with a fixed 35 mm of port, so valve flow does not depend on the grid.
- **Combustion** follows a Wiebe curve. The burn duration depends on speed, load and residual gas, and varies from cycle to cycle; spark advance follows the burn duration as an engine map would. Mixture strength changes heat release, burn speed and misfire.
- **Heat loss** to the cylinder walls follows Woschni's correlation.
- **Friction** is a mean effective pressure that rises with engine speed.

### Engine kinds

- **Four-stroke piston engines** with any number of cylinders and banks: inline, V, flat, VR, W and radial layouts are one model with different geometry. Firing angles are given per cylinder, so cross-plane and flat-plane V8s differ only in those angles.
- **Two-strokes**, with crankcase compression, reed, piston-port or disc induction, piston-controlled exhaust and transfer ports, a scavenging model, and tapered expansion chambers whose returning wave produces the power band.
- **Wankel rotaries**, with three chambers per rotor on a 1080-degree cycle, sinusoidal chamber volume and ports that the rotor uncovers.

### Forced induction

- **Roots and twin-screw superchargers** are modelled as rotor pockets, each with its own gas, carried from inlet to outlet at a fixed ratio to the crank. When a Roots pocket opens to the outlet at inlet pressure, outlet gas rushes back into it. Those backflow pulses are the whine, at pockets × rotor speed, and the work done on the pocket gas is the drive torque, so the blower's inefficiency also comes out of the model. Leakage, a bypass valve and an intercooler are orifices.
- **Turbochargers.** The compressor is a non-dimensional speed line: the Moore-Greitzer cubic left of the surge line and through reverse flow, a parabola to choke on the right, with pressure ratio scaling with tip speed. The flow through it is a state of a Greitzer duct, so surge can occur when the throttle shuts. The turbine is a quasi-steady nozzle with an efficiency that depends on blade speed ratio. The shaft is one inertia, so turbo lag emerges rather than being scripted. A wastegate (spring and diaphragm, with optional electronic boost control) and a blow-off valve (venting to the air through a radiating pipe, or recirculating) complete it. Parallel twin turbos are supported.
- **Turbo whistle** cannot come out of a one-dimensional model, which has no blades. It is a stand-in: tones at the blade-pass frequencies of the simulated shaft speed, scaled by the simulated pressure rise and tip speed.

### Fueling, afterfire and Drive

- **Afterfire.** Unburned fuel and air leave the cylinders with the exhaust and collect in each exhaust collector. When they ignite, the heat goes into the collector volume and the pressure pulse travels and radiates like everything else. A rich mixture, fuel on the overrun, a spark-cut limiter, or fuel left on the port walls after a lift ("lift-off pops") can each make it happen.
- **Vehicles in Drive.** In Drive the engine pushes a vehicle through a slipping clutch, a gearbox with automatic shifts, a driveline loss, tyres whose force rises with slip to a peak and then falls, rolling resistance and aerodynamic drag. A real engine's definition may describe the car or motorcycle it came in (weight, gear ratios, final drive, tyre, driven wheels); other engines push a generic car scaled to their displacement.

### What is not first-principles

These parts are stand-ins rather than physics:

- Each cylinder or rotary chamber has an independent exhaust turbulence signal. Its strength and bandwidth follow the upstream gas state and the opening area. The model also includes jet noise at each tailpipe.
- Structure noise combines five estimated block resonances, combustion bursts, valve impacts, continuous mechanical noise and a fan on selected air-cooled engines.
- Turbo whistle, described above.
- A treble loss in the characteristic pipes, fitted to match the grid solver; without it, shocks that are real in the model reach the tailpipe and radiate as clicks.
- The idle control, rev limiter and overrun fuel cut imitate an engine computer.
- The live mix uses a fixed loudness reference for each stock preset, gentle compression and a soft limiter. In **Workshop → Live listening position**, switch between Balanced, Rear, Engine bay and Cabin without restarting the engine. Balanced is the default. The position control affects live playback and browser capture. Sample packs use Balanced and the command-line renderer keeps its own scene mix. See [listening tests](docs/listening.md).

## Code layout

```
sim/                 the simulator, in Rust (one crate: library, CLI, WebAssembly C ABI)
  src/gas.rs         gas constants, HLLC flux, pipe-end boundary states, orifice flow
  src/pipe.rs        grid pipes, open-end radiation load
  src/wave.rs        pipes along characteristics, boundary-layer loss, muffler terms
  src/engine.rs      cylinders, combustion, heat, valves, plumbing, sound sources, crank, Drive
  src/boost.rs       Roots and twin-screw superchargers
  src/turbo.rs       turbochargers
  src/spec.rs        the engine-definition format and its derived defaults
  src/live.rs        the real-time session used by the browser, and its WebAssembly C ABI
  src/lib.rs         the crate root and the quality levels
  src/acoustics.rs   exhaust-port turbulence, pipe wall and muffler lining losses
  src/audio.rs       decimation to 48 kHz, stereo level detector, WAV output
  src/render.rs      scene playback, mixing, peak control and recording
  src/telemetry.rs   frame description and strobe timing shared by CLI and live sessions
  src/prof.rs        optional section timers (cargo build --features prof)
  src/main.rs        the engsim CLI; *check.rs hold the CLI's test rigs
  build.rs           embeds engines/defs into the binary
engines/
  defs/              one JSON definition per engine; ORDER lists them
  research/          the sourced data behind each real engine (format: SCHEMA.md)
  fixtures/          test-only definitions, never in the app
  VALIDATION.md      simulated against published torque and power
live/                the web app (HTML, JavaScript, the AudioWorklet, engsim.wasm, link-preview images)
viz/                 three.js engine model shared by the app and the video renderer
scenes/              scene files for offline renders
tools/               build, test and render scripts
docs/                physics.md, engine-definitions.md
```

## Building and running

Requirements: Rust (stable, through [rustup](https://rustup.rs/)), Python 3, Node.js and npm. The browser tests and the renderers also need `pip install playwright numpy pillow` and `playwright install chromium`; the renderers need FFmpeg on the path. A few analysis scripts use SciPy and Matplotlib.

Build output goes to folders ending in `.nosync` (`sim/target.nosync`, `out.nosync`, `dist.nosync`, `viz/vendor.nosync`), which git ignores.

### The simulator and its CLI

```sh
cd sim
cargo build --release
./target.nosync/release/engsim list                     # every engine in the library
./target.nosync/release/engsim selftest                 # tube resonance and mass conservation
./target.nosync/release/engsim libtest                  # definition-format checks
./target.nosync/release/engsim dyno v8_cross            # torque and power at full throttle across speeds
./target.nosync/release/engsim idle                     # every engine idles and recovers from a blip (several minutes)
./target.nosync/release/engsim validate                 # real engines against their published figures (a few minutes)
./target.nosync/release/engsim drive gm_ls3             # a standing start in the engine's own car
./target.nosync/release/engsim spec honda_b18c5         # a definition with every derived field
```

Running `engsim` with no arguments prints the main commands. The others are `idle`, `drive`, `turbo` (the turbocharger rigs), `trace` (one cycle of pressures), `bench`, `live` and `dump`; `sim/src/main.rs` documents their arguments.

Quality levels set the internal sample rate and the pipe solver:

| Level | Rate | Pipes |
|---|---|---|
| `final` | 192 kHz | grid, 8 mm exhaust and 5 mm intake cells |
| `live96`, `live48` | 96 or 48 kHz | grid, cells sized to each pipe's wave speed |
| `live96+W`, `live48+W` | 96 or 48 kHz | characteristics for snorkel, charge pipes and eligible runners, grid throughout the exhaust |

The browser uses `live48+W` (light) and `live96+W` (heavy), each with two arithmetic shortcuts (`+m`, `+r`) whose differences from the plain levels are at the level of rounding.

### Offline renders

A scene file sets the engine, the throttle over time, the mode (`free`, `dyno` or `drive`), the quality and any definition overrides:

```sh
sim/target.nosync/release/engsim render scenes/v8_cross_revs.json out.nosync/v8_cross_revs   # stems, mix.wav, telemetry
python3 tools/analyze.py out.nosync/v8_cross_revs 6.0                                      # levels, spectrum, spectrogram
```

For a shorter listening set, try `ls9_pull`, `quattro_pull` and `twostroke_blips` in `scenes/`. All three use the 192 kHz solver. Renders write 48 kHz audio. Use `mix.wav` for listening and the float stems for pressure measurements. Only the listening mix receives an 8 ms taper at each end and a stereo gain trim for reconstruction headroom.

The analyzer uses the chamber count and crank cycle from `telemetry.json`. The optional cylinder count is a fallback for old renders. Add `--peaks` to check reconstruction peaks in the finished WAV with a separate 4× resampler (requires SciPy). Scene errors such as unknown quality names, invalid drive settings and unknown engine override keys now return exit code 2. Custom simulation rates must be whole multiples of 48 kHz for rendering.

After building the CLI, run `python3 tools/audio_test.py` from the repository root for short renders that check warmup, output length, shift transients, strobe timing, exhaust noise and bad inputs. Run `cargo test --locked` in `sim/` for the delay-line, peak-meter, turbulence and liner tests.

### The web app

```sh
sh tools/build_wasm.sh                              # rebuilds live/engsim.wasm (only needed after changing sim/ or engines/)
npm install --prefix viz/vendor.nosync three@0.170.0
python3 tools/serve.py 47613                        # run from the repository root; serves it
```

Then open <http://127.0.0.1:47613/live/> in a current version of Chrome, Edge, Firefox or Safari (16.4 or later); it runs best on a desktop computer. The page needs WebAssembly SIMD, AudioWorklet and WebGL 2. `tools/build_wasm.sh` needs the `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`). Hold Space for throttle (1 to 9 and 0 for part and full throttle); D toggles Drive and Neutral; Q and E shift; the arrow keys step through the engines. The Workshop panel rebuilds the running engine with other pipe lengths, cam overlap and so on.

A built copy of `live/engsim.wasm` is committed, so the page runs without a Rust toolchain.

Tests:

```sh
node --test tools/worklet_test.mjs       # worklet, throttle steps, engine changes, mono and odd block sizes
node tools/live_test.mjs                 # the real-time session, run the way the audio thread runs it
node tools/live_load.mjs                 # both live qualities for every engine
node tools/perf_bench.mjs --memory i4 v8_cross w16   # Wasm linear memory with one and two sessions
python3 tools/live_browser_test.py       # headless Chromium: real AudioContext, worklet and WebAssembly
python3 tools/app_all_engines.py         # every engine loads and runs in the app
```

To build a self-contained static site and check it:

```sh
python3 tools/build_site.py                          # writes dist.nosync/enginesynth
python3 tools/site_test.py --local dist.nosync
```

`build_site.py --url <address> --public` sets absolute link-preview addresses and drops the `noindex` tag.

### The video renderer

Two renderers draw the simulated engine with three.js in headless Chromium and mux the simulator's own sound with FFmpeg:

```sh
# a scene render, frame by frame from its telemetry (options in viz/README.md)
python3 tools/render_video.py out.nosync/v8_cross_revs out.nosync/v8_cross_revs.mp4 --params "view=front"
# the live page itself, rendered offline: a launch from rest in the engine's own car
python3 tools/render_live_video.py bmw_s54b32 --size 1920x1080
```

Neither is a screen recording: the page's clock is replaced so every frame is drawn for its instant, and the sound is the samples computed for those frames. At speed the crank turns too fast for 60 frames per second, so scene renders are strobed and say so on screen.

## Engine definitions

An engine is a JSON file of geometry and timing: bore, stroke, rod length, compression ratio, firing angles, valve sizes and events, pipe lengths and diameters, and optional blocks for boost and a vehicle. Anything left out is derived from bore, stroke and cylinder count. [docs/engine-definitions.md](docs/engine-definitions.md) describes the format.

**Sourcing rule.** A definition models a real engine only if public sources give at least its bore, stroke, compression ratio, layout and firing pattern. Every number taken from a source is traced to it: the URL is in the definition's `sources` and in its research file in `engines/research/`, which records where each value was read and what could not be found. Every other number is an estimate and is listed as one in the definition's `notes`. To bring simulated output near the published figures, only estimated fields are tuned; a sourced number is never changed to make the output fit. Engines without enough public data are kept as generic engines and labelled as such.

### Rally Positano

Search **Rally Positano** in the engine library to see these four cars together. Each game name also works as a search alias. The presets use historical engine specifications, so the displacement and rev range can differ from the game. For example, the Peugeot uses the 1,775 cc competition engine. See the research records for source conflicts and estimates.

| Game car | Historical engine and research | Preset |
|---|---|---|
| Costiera 205 | [Peugeot 205 Turbo 16 Evo 2](engines/research/peugeot_205_t16_evo2.json) | `peugeot_205_t16_evo2` |
| Amalfi 037 | [Lancia Rally 037 Evo 2](engines/research/lancia_037_evo2.json) | `lancia_037_evo2` |
| Brennero S1 | [Audi Sport quattro S1 E2](engines/research/audi_sport_quattro_s1_e2.json) | `audi_sport_quattro_s1_e2` |
| Tirrena RS | [Porsche 911 Carrera RS 3.0](engines/research/porsche_911_77_rs.json) | `porsche_911_77_rs` |

## Accuracy against published figures

[Full validation results](engines/VALIDATION.md) come from `engsim validate --write`. This runs the grid at 96 kHz at each definition’s published peak-torque and peak-power speeds. Of the 62 engines with reference points, 49 are within 5% on every available point and 59 within 10%, using the rounded errors below. The largest power shortfalls are 19% on the Kawasaki H2 750, 15% on the Yamaha R1 and 14% on the Ducati Desmosedici Stradale. The browser’s Heavy mode also uses 96 kHz but solves some pipes along characteristics.

| Engine | Modelled on | Torque: simulated vs published | Power: simulated vs published |
|---|---|---|---|
| `ktm_620_lc4e` | KTM 620 LC4-E, 609 cc (620 Duke), c. 1998 | 56 vs 60 N·m at 5500 rpm (-7%) | 38 vs 40 kW at 7000 rpm (-6%) |
| `harley_twin_cam_88` | Harley-Davidson Twin Cam 88 (1450 cc), carburetted, 1999-2006 | 109 vs 117 N·m at 3500 rpm (-7%) | 50 vs 49 kW at 5200 rpm (+3%) |
| `ducati_1098_testastretta` | Ducati Testastretta Evoluzione 1099 cc L-twin, Ducati 1098 / 1098 S, 2007-2008 | 122 vs 123 N·m at 8000 rpm (-1%) | 113 vs 119 kW at 9750 rpm (-6%) |
| `yamaha_cp2_689` | Yamaha CP2 689 cc parallel twin, MT-07 / FZ-07, 2014 on | 69 vs 68 N·m at 6500 rpm (+1%) | 54 vs 55 kW at 9000 rpm (-1%) |
| `triumph_bonneville_865` | Triumph Bonneville T100 865 cc air-cooled parallel twin, carburetted, 2005-2007 | 69 vs 68 N·m at 6000 rpm (+2%) | 47 vs 47 kW at 7250 rpm (+1%) |
| `kawasaki_ex500` | Kawasaki EX500 (Ninja 500R / GPZ500S) 498 cc parallel twin, 1987-2009 | 47 vs 46 N·m at 8500 rpm (+1%) | 44 vs 44 kW at 9800 rpm (-1%) |
| `triumph_daytona_675` | Triumph Daytona 675 674.8 cc inline-three, 2006-2008 (up to VIN 381274) | 68 vs 72 N·m at 11750 rpm (-6%) | 84 vs 92 kW at 12500 rpm (-8%) |
| `toyota_4a_ge` | Toyota 4A-GE first generation (big port, T-VIS), European specification without catalyst (10.0:1), AE86 Corolla GT, 1983 on | 144 vs 142 N·m at 5200 rpm (+2%) | 92 vs 91 kW at 6600 rpm (+2%) |
| `honda_b18c5` | Honda B18C5, Acura Integra Type R (US), 1997-2001 | 181 vs 176 N·m at 7300 rpm (+2%) | 141 vs 145 kW at 8000 rpm (-3%) |
| `honda_f20c` | Honda F20C, Honda S2000 AP1, Japanese specification (11.7:1) as launched in 1999 | 215 vs 218 N·m at 7500 rpm (-2%) | 182 vs 184 kW at 8300 rpm (-1%) |
| `honda_k20a` | Honda K20A, Integra TYPE R (DC5), Japanese specification (11.5:1), 2001-2004 | 204 vs 206 N·m at 7000 rpm (-1%) | 161 vs 162 kW at 8000 rpm (-1%) |
| `honda_k20c1` | Honda K20C1 2.0 L DOHC VTEC turbocharged inline-four, Civic Type R (FK8), US specification, 2017-2021 | 401 vs 400 N·m at 3500 rpm (+0%) | 237 vs 228 kW at 6500 rpm (+4%) |
| `peugeot_205_t16_evo2` | Peugeot 205 Turbo 16 Evolution 2, XU8T, 1985–86 | 485 vs 490 N·m at 5000 rpm (-1%) | 329 vs 316 kW at 7500 rpm (+4%) |
| `lancia_037_evo2` | Lancia Rally 037 Evoluzione 2, Abarth Volumex R18, 1984–85 | 324 vs 320 N·m at 5500 rpm (+1%) | 241 vs 242 kW at 8000 rpm (-1%) |
| `porsche_944s_m44_40` | Porsche M44/40 2.5 L 16-valve inline-four, 944 S, 1987-1988 | 234 vs 230 N·m at 4300 rpm (+2%) | 138 vs 140 kW at 6000 rpm (-1%) |
| `bmw_s14b23` | BMW S14B23 with catalytic converter, E30 M3, 1986-1989 (195 PS) | 227 vs 230 N·m at 4750 rpm (-1%) | 142 vs 143 kW at 6750 rpm (-1%) |
| `vw_07k_25_cbta` | Volkswagen 2.5 L inline-five, engine code CBTA/CBUA (07K), 2008-2014 | 247 vs 240 N·m at 4250 rpm (+3%) | 124 vs 125 kW at 5700 rpm (-1%) |
| `audi_rr_20v_turbo` | Audi RR 2.2 L DOHC 20-valve turbocharged inline-five, Audi quattro 20V (Ur-quattro), 1989-1991 | 310 vs 309 N·m at 1950 rpm (+0%) | 163 vs 162 kW at 5900 rpm (+1%) |
| `audi_sport_quattro_s1_e2` | Audi Sport quattro S1 E2, 1985 rally specification (350 kW) | 465 vs 480 N·m at 5500 rpm (-3%) | 344 vs 350 kW at 7500 rpm (-2%) |
| `bmw_s54b32` | BMW S54B32, E46 M3, 2000-2006 | 368 vs 365 N·m at 4900 rpm (+1%) | 250 vs 252 kW at 7900 rpm (-1%) |
| `toyota_2jz_ge` | Toyota 2JZ-GE without VVT-i, 1991-1997 (Supra, Aristo/GS 300, SC 300) | 298 vs 279 N·m at 4800 rpm (+7%) | 154 vs 162 kW at 5800 rpm (-5%) |
| `buick_320_straight8` | Buick 320 cu in Fireball straight-eight, Series 70 Roadmaster, 1950 Dynaflow rating | 362 vs 380 N·m at 2000 rpm (-5%) | 117 vs 113 kW at 3600 rpm (+3%) |
| `vw_vr6_aaa` | Volkswagen VR6 2.8 L 12-valve, engine code AAA, 1991-1999 | 240 vs 235 N·m at 4200 rpm (+2%) | 121 vs 128 kW at 5800 rpm (-6%) |
| `nissan_vq35de` | Nissan VQ35DE, 350Z base engine, 2003-2005 | 366 vs 371 N·m at 4800 rpm (-1%) | 221 vs 214 kW at 6200 rpm (+3%) |
| `buick_3800_l36` | Buick 3800 Series II L36, 1995-2005 | n/a | n/a |
| `buick_3800_l67` | GM 3800 Series II L67 supercharged V6 with the Generation III Eaton M90, 1998-2003 rating (Regal GS, Grand Prix GTP, Park Avenue Ultra, Bonneville SSEi) | 372 vs 380 N·m at 3600 rpm (-2%) | 173 vs 179 kW at 5200 rpm (-3%) |
| `buick_231_oddfire` | Buick 231 cu in V6, odd-fire, 1975 to early 1977 | n/a | n/a |
| `subaru_ej253` | Subaru EJ253 2.5 L SOHC flat-four with i-AVLS, US 2006 Legacy / Outback 2.5i | 227 vs 229 N·m at 4400 rpm (-1%) | 134 vs 130 kW at 6000 rpm (+3%) |
| `vw_type1_1600dp` | Volkswagen Type 1 1600 dual-port (1584 cc, European 50 PS, engine code AD/AS), Beetle 1302 S / 1303 S, 1970-1980 | 101 vs 106 N·m at 2800 rpm (-5%) | 39 vs 37 kW at 4000 rpm (+5%) |
| `citroen_2cv_375` | Citroën 2CV flat-twin, type A, 375 cc (62 x 62 mm, 6.2:1, 9 ch at 3500 rpm), 2CV A and AU, 1949-1955 | 20 vs 20 N·m at 2000 rpm (+2%) | 7 vs 7 kW at 3500 rpm (+4%) |
| `citroen_2cv_425` | Citroën 2CV flat-twin, type A 53, 425 cc (66 x 62 mm, 7.5:1, 16 DIN-PS / 18 ch SAE at 5000 rpm), 2CV AZ / AZAM, February 1963 to February 1970 | 26 vs 25 N·m at 3500 rpm (+4%) | 12 vs 12 kW at 5000 rpm (+6%) |
| `citroen_2cv_435` | Citroën flat-twin type A 79/1 (plate AYA 2), 435 cc (68.5 x 59 mm, 8.5:1, 24 ch DIN / 26 ch SAE at 6750 rpm), 2CV 4 1970-1979 (Dyane from 1968) | 29 vs 28 N·m at 4000 rpm (+5%) | 18 vs 18 kW at 6750 rpm (+3%) |
| `citroen_2cv_602` | Citroën flat-twin type M 28/1, plate A 06/635, 602 cc (74 x 70 mm, 8.5:1, 29 ch DIN at 5750 rpm, two-stage Solex 26/35 CSIC), 2CV 6 September 1978 to July 1990 | 41 vs 39 N·m at 3500 rpm (+4%) | 22 vs 21 kW at 5750 rpm (+2%) |
| `porsche_m97_21` | Porsche M97.21 3.4 L flat-six, 987 Cayman S 2006-2008 and Boxster S 2007-2008 | 345 vs 340 N·m at 4400 rpm (+1%) | 217 vs 217 kW at 6250 rpm (+0%) |
| `porsche_m96_76` | Porsche M96/76 3.6 L flat-six, 996 GT3 Mk I, 1999-2001 | 394 vs 370 N·m at 5000 rpm (+6%) | 260 vs 265 kW at 7200 rpm (-2%) |
| `porsche_911_77_rs` | Porsche 911 Carrera RS 3.0, type 911/77, 1974 | 283 vs 275 N·m at 5000 rpm (+3%) | 170 vs 172 kW at 6200 rpm (-1%) |
| `porsche_930_60` | Porsche 930/60 3.3 L turbocharged flat-six, 911 Turbo 3.3 (930), 1978 model year, rest of world | 419 vs 412 N·m at 4000 rpm (+2%) | 232 vs 221 kW at 5500 rpm (+5%) |
| `ford_voodoo_52` | Ford 5.2 L "Voodoo" V8, Shelby GT350 (2015-2020) | 587 vs 582 N·m at 4750 rpm (+1%) | 399 vs 392 kW at 7500 rpm (+2%) |
| `maserati_f136s_42` | Maserati F136 S 4.2 L V8, Quattroporte V DuoSelect, 2004-2008 | 452 vs 451 N·m at 4500 rpm (+0%) | 290 vs 294 kW at 7000 rpm (-1%) |
| `maserati_f136yg_47` | Maserati F136 YG 4.7 L V8, Quattroporte S, 2008-2010 | 505 vs 490 N·m at 4750 rpm (+3%) | 315 vs 317 kW at 7000 rpm (-1%) |
| `maserati_f154_38tt` | Maserati F154 AM 3.8 L twin-turbocharged V8, Quattroporte VI (M156) GTS, 2013-2016 (530 PS) | 660 vs 650 N·m at 2000 rpm (+2%) | 381 vs 390 kW at 6800 rpm (-2%) |
| `cosworth_dfv_1967` | Ford Cosworth DFV 3.0 L Formula One V8, 1967 specification (Lotus 49) | 324 vs 332 N·m at 8500 rpm (-2%) | 301 vs 302 kW at 9000 rpm (-0%) |
| `dodge_viper_84_v10` | Dodge / SRT Viper 8.4 L V10 (Gen V, 2013-2017) | 827 vs 813 N·m at 4950 rpm (+2%) | 471 vs 477 kW at 6150 rpm (-1%) |
| `lamborghini_52_v10` | Lamborghini 5.2 L V10, Gallardo LP560-4 (2008-2013) | 544 vs 540 N·m at 6500 rpm (+1%) | 404 vs 412 kW at 8000 rpm (-2%) |
| `bmw_s85b50` | BMW S85B50, E60 M5 / E63 M6, 2005-2010 | 533 vs 520 N·m at 6100 rpm (+2%) | 378 vs 373 kW at 7750 rpm (+1%) |
| `lexus_1lr_gue` | Lexus 1LR-GUE 4.8 L V10, LFA (2010-2012) | 499 vs 480 N·m at 7000 rpm (+4%) | 400 vs 412 kW at 8700 rpm (-3%) |
| `porsche_carrera_gt_v10` | Porsche Carrera GT 5.7 L V10, type 980/01 (2003-2006) | 596 vs 590 N·m at 5750 rpm (+1%) | 437 vs 450 kW at 8000 rpm (-3%) |
| `bmw_s70_2_v12` | BMW S70/2 6.1 L V12, McLaren F1 (1993-1998) | 662 vs 651 N·m at 5600 rpm (+2%) | 461 vs 461 kW at 7500 rpm (+0%) |
| `lamborghini_l539_v12` | Lamborghini L539 6.5 L V12, Aventador LP 700-4 (2011 specification) | 685 vs 690 N·m at 5500 rpm (-1%) | 527 vs 515 kW at 8250 rpm (+2%) |
| `vw_w12_6l` | Volkswagen Group 6.0 L W12, Audi A8 L W12 code BSB (2004 on) | 595 vs 580 N·m at 4000 rpm (+3%) | 332 vs 335 kW at 6200 rpm (-1%) |
| `cadillac_v16_452` | Cadillac Series 452 V-16, 7.4 L overhead-valve (1930-1937) | 429 vs 434 N·m at 1400 rpm (-1%) | 119 vs 123 kW at 3400 rpm (-3%) |
| `continental_w670` | Continental W670-6A / R-670-5 (Boeing-Stearman PT-17), 220 hp | n/a | 166 vs 164 kW at 2075 rpm (+1%) |
| `mazda_13b_fc_na` | Mazda 13B six-port, naturally aspirated (RX-7 FC Series 5, 1989-1991) | 188 vs 190 N·m at 4000 rpm (-1%) | 126 vs 119 kW at 7000 rpm (+6%) |
| `mazda_13b_msp_renesis` | Mazda 13B-MSP Renesis, high-power six-port (RX-8, 2003 launch specification) | 207 vs 216 N·m at 5500 rpm (-4%) | 184 vs 177 kW at 8500 rpm (+4%) |
| `gm_ls3` | GM LS3 6.2 L V8, Chevrolet Corvette C6 (2008-2013) | 575 vs 575 N·m at 4600 rpm (-0%) | 319 vs 321 kW at 5900 rpm (-1%) |
| `gm_ls9` | GM LS9 6.2 L supercharged V8, Chevrolet Corvette ZR1 (C6, 2009-2013) | 841 vs 819 N·m at 3800 rpm (+3%) | 471 vs 476 kW at 6500 rpm (-1%) |
| `dodge_hellcat_62` | Chrysler/SRT 6.2 L supercharged Hemi V8 "Hellcat", 2015 Dodge Challenger and Charger SRT Hellcat | 894 vs 881 N·m at 4800 rpm (+1%) | 518 vs 527 kW at 6000 rpm (-2%) |
| `chevrolet_lt1_350_1970` | Chevrolet 350 LT-1 (RPO LT1), 1970 Corvette, 370 hp SAE gross | 528 vs 515 N·m at 4000 rpm (+3%) | 275 vs 276 kW at 6000 rpm (-0%) |
| `ford_289_gt40` | Ford 289 small-block V8, GT40 Mk I competition specification (1965) | 427 vs 447 N·m at 5500 rpm (-5%) | 270 vs 283 kW at 6500 rpm (-4%) |
| `ford_289_gt40_180` | Ford 289 small-block V8, GT40 Mk I competition specification (1965) | 453 vs 447 N·m at 5500 rpm (+1%) | 278 vs 283 kW at 6500 rpm (-2%) |
| `yamaha_r1_crossplane` | Yamaha YZF-R1 cross-plane inline-four (model code 14B), 2009-2014; 2009 data | 104 vs 116 N·m at 10000 rpm (-10%) | 113 vs 134 kW at 12500 rpm (-15%) |
| `ducati_desmosedici_stradale` | Ducati Desmosedici Stradale 1103 cc V4, Panigale V4 / V4 S, 2018 | 122 vs 124 N·m at 10000 rpm (-1%) | 135 vs 158 kW at 13000 rpm (-14%) |
| `kawasaki_h2_750` | Kawasaki H2 Mach IV 750 (1972) | 67 vs 77 N·m at 6500 rpm (-13%) | 45 vs 55 kW at 6800 rpm (-19%) |
| `trabant_p601` | Trabant P 601, engine P 65/66 (594.5 cc, 26 DIN-PS, 7.5:1), 1974-1985 | 50 vs 54 N·m at 3000 rpm (-8%) | 20 vs 19 kW at 4200 rpm (+4%) |

Matching peak torque and power was reached by tuning estimated fields (cams, valve sizes, pipe lengths, friction and heat factors), and almost no engine has public cam data. A close fit says the engine breathes and burns at about the right rate; it does not show that the engine sounds like the real one.

## Limitations

What the model leaves out or gets wrong, as far as is known:

- **Limited recording data.** The [F20C listening study](docs/listening.md#honda-f20c-engine-bay) compares relative spectral energy against one engine-bay recording with estimated RPM and unknown load. The library lacks controlled vehicle-by-vehicle acoustic validation.
- **One gas.** γ is fixed at 4/3 for air and burned gas alike, and gas composition is not tracked in the pipes.
- **Plane waves only.** The pipes are one-dimensional: no bends, no cross-modes, no three-dimensional muffler acoustics. Mufflers are a pipe section (on the grid) or fitted loss terms (on characteristics).
- **Sound radiation** starts with point sources in free air. The listener profiles approximate shielding, propagation and reflections with generic filters. They lack measured vehicle geometry and source directivity.
- **Combustion** is a single-zone Wiebe burn with an empirical duration. There is no flame model, no knock model (boosted engines may use a simple knock-limited retard), and spark timing follows burn duration rather than a real engine map.
- **Friction** rises with engine speed regardless of stroke, which penalises short-stroke engines above about 12,000 rpm.
- **Two-strokes** trap too little of their fresh charge, so tuned two-strokes tend to make less than their published output. There is no power valve.
- **Rotaries** have no apex-seal leakage; port timings of the generic rotaries are typical values, not measurements.
- **Idle speed** settles above its target on many engines, by up to about 20%, most of them engines with one throttle per cylinder (`engsim idle` prints each engine's target and settled speed).
- **Not expressible in a definition yet:** variable cam phasing, variable or two-stage intakes, carburettor venturis, balance pipes, throttles behind a shared airbox, cylinder offset (VR6, W12), master-and-link rods, propeller load, direct injection, sequential twin turbos.
- **Forced induction.** Compressor maps, turbine areas, blower internals and boost-control gains are estimates for every engine, and the quasi-steady turbine is known to misstate mass flow and power under pulsating flow. The turbo whistle is a stand-in. The ECU's boost map by engine speed is not modelled (one target at all speeds).
- **Drive** has no wheelie model, no gearbox or wheel inertia, no downforce and no torque converter.
- **Real time.** The heaviest engines do not keep up at the heavy quality level on every computer, and phones may not keep up at all.

## Credits

- **[Chimera](https://github.com/jamesondh/chimera-vocal-synth)**, a voice synthesizer built by simulating the physics of the voice, was the inspiration for building an engine synthesizer the same way.
- **[engine-sim](https://github.com/ange-yaghi/engine-sim)** by Ange Yaghi is a related project that also simulates engines to produce their sound. Engine Synthesizer was written independently. It is not based on engine-sim and uses none of its code.
- The code and documentation were written by Claude, Anthropic's AI model, working with Joel Johnson, who directed the project and judged the sound by ear.
- Engine data comes from the manufacturers' documents, period road tests, service manuals, Wikipedia and enthusiast sources cited in each research file.

## License

MIT, Copyright (c) 2026 Joel Johnson. See [LICENSE](LICENSE). Third-party components are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
