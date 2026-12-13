# live/

The playable engine synthesizer. Serve the repository root with any static server and open `/live/`:

```
python3 -m http.server 47613 --bind 127.0.0.1
```

- `engsim.wasm`: the simulator, built by `tools/build_wasm.sh` from `sim/`.
- `worklet.js`: runs it on the audio thread.
- `engine.js`: `LiveEngine`, the page-side handle (throttle, gears, engine swaps, telemetry frames).
- Fueling on `LiveEngine` (remembered across engine swaps, like throttle and drive mode): `setMixture(phi)` sets the fuel-air equivalence ratio (1 stoichiometric, clamped to 0.7..1.7); `setOverrunFuel(x)` the share of overrun cycles that are fueled instead of cut (0..1; fueled ones burn late and pop); `setLimiter('fuel' | 'spark')` the rev limiter type. Getters `mixture`, `overrunFuel`, `limiter`. The mock engine accepts and ignores them.
- Afterfire telemetry: the header's `afterfire: {offset, count, glow_ms}` gives, for each exhaust group (collector), one value per frame at `frame[offset + g]`: the afterfire heat-release rate there, 0..1, held with a `glow_ms` decay so a 1.5 ms flash shows at 60 fps. It is updated at the moment a strobe frame is shown, not at its crank phase. Group `g` is the `group` field of that group's primaries in `pipes`, and its collector is the volume `collector<g+1>`. Engines with a pipe per cylinder (the two-strokes) have one value, always 0.
- `engine.js`: `LiveEngine`, the page-side handle (throttle, gears, engine swaps, telemetry frames). `LiveEngine.preview(engine, overrides)` returns `{header, frame}` without an audio context; `setQuality('auto' | 'light' | 'heavy')` rebuilds at another level; `level` is the running level; a `stats` event follows each load report; `LiveEngine.slow = k` (test hook, set before `create`) makes the simulator k times as costly.
- `og.jpg` and `og/<engine id>.jpg`: the link-preview images of the root page and of each engine's page (`e/<id>/`, made by `tools/build_site.py`), rendered by `tools/render_og_all.py`.
- `controls.css`: the key-cap controls; part 1 is the skin (custom properties on one root class), part 2 layout and motion.
- `firstrun.js`: the first-run teaching sequence (`?firstrun=1` forces it, `?firstrun=0` skips it).
- The rest is the interface.

The audio context must run at 48 kHz: `new AudioContext({sampleRate: 48000})`.

## Calibration and load reporting

The calibration worker instantiates the same compiled module as the page with its own memory.
It measures 60 blocks after 20 warmup blocks. Startup takes the best of three runs on the inline four.
Browsers that cannot start a module worker run the same trials in short batches on the page.
Light predictions use stock grid cell and wave segment counts, calibrated to the device.
Actual worklet observations take precedence. When changing presets, geometry or the Light solver,
regenerate the counts from the repository root and check the prediction error in Chromium.

```sh
(cd sim && cargo run --release --features prof --example live_cost) > live/cost.js
python3 tools/public_test.py performance predict
```

The Audio panel reports the latest window of callbacks. `stats.buildMs` times engine construction
through header preparation, separately from rendering. `stats.maxMs` and `stats.load` include the
telemetry copy and post. The five `stats.histogram` bins count callback durations up to 50%, 100%,
150%, 200% and above 200% of the block budget. `stats.overBudget` allows 1 ms for rounding when
only a millisecond clock is available. It can undercount small overruns. The legacy `stats.dropped`
counts overloaded reporting windows since the last rebuild. Neither count measures audible gaps.

Live playback requests the browser's interactive buffer at 48 kHz. The minimum buffer can
underrun on bursty devices even when average load is low. Buffer shows the browser's base
latency, already included in the output estimate. Session dropouts counts browser-reported
underruns across engine switches until reload. Browsers without this counter show “unavailable”.

For performance-only changes, save the previous Wasm before building. Check the short throttle
sequence across the library and longer drives of the LS9, Viper and W16 against the saved file.
Any difference in stereo samples, telemetry, sequence or RPM fails the comparison.

```sh
node tools/live_equivalence.mjs previous.wasm
node tools/live_equivalence.mjs previous.wasm --heavy
node tools/live_equivalence.mjs previous.wasm --drive
node tools/worklet_test.mjs
```

## Exporting an engine for Rally Positano

Start the selected engine, apply any Workshop edits and choose **Export** in the top bar. On narrow screens use the download icon. Pick Light or Heavy, build the sound pack and download the ZIP. Both levels write 48 kHz WAVs. The second setting runs the simulator at 96 kHz before downsampling. Closing the dialog cancels a running job. No audio is uploaded.

The export worker owns a separate WebAssembly instance. It captures free-running idle, nine loaded and five coasting points spanning the engine's range. It uses the live mixer on a steady dyno, warm-up in whole combustion cycles, an integral-cycle splice with a raised-cosine overlap and a waveform-matched join at idle. The additional turbo bank captures the same operating points with shaft whistle muted. Vent shots come from vent microphones. Recirculation and other transitions are short recordings of the corresponding intake or exhaust stem. The limiter setting is preserved as metadata. No loop is recorded beyond redline.

The archive includes a standalone Web Audio sample player, engine.json, event WAVs, and a separate ten-loop compatibility folder. See [the included guide](pack-guide.txt) for integration. The compatibility files use the game's fixed reference speeds. For per-car sounds, native RPMs and sample-only boost effects use the included player. Partial load, boost history and transient timing are approximations.

After changing the Rust API, rebuild with `sh tools/build_wasm.sh`. Run `node tools/pack_test.mjs single twostroke_250 wankel2 audi_rr_20v_turbo` from the repository root to check preset ranges, cycle lengths, WAV encoding, routing, loop joins and the ZIP directory. Run `python3 tools/build_site.py` for the static site.
