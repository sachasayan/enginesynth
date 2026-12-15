// Capture stock F20C and the previous unity-gain mechanical sources at identical inputs.
// node tools/f20c_capture.mjs output-directory [original|revised] [path-to-wasm]
import fs from 'node:fs';
import assert from 'node:assert/strict';
import path from 'node:path';

const [, , dir, only, wasm = new URL('../live/engsim.wasm', import.meta.url)] = process.argv;
fs.mkdirSync(dir, {recursive: true});
const {instance: {exports: x}} = await WebAssembly.instantiate(fs.readFileSync(wasm), {});
const n = 4800, out = x.es_alloc(n * 8);
const cases = [[3330, .1], [3330, .25], [3330, .5], [3330, 1], [2850, .1], [3900, .1], [0, 0]];
for (const version of ['original', 'revised']) {
  if (only && version !== only) continue;
  const overrides = version === 'original' && process.argv[4] === undefined ?
    {mechanical_noise_gain: 1, valve_tick_gain: 1} : {};
  const bytes = new TextEncoder().encode(JSON.stringify({engine:'honda_f20c', overrides}));
  const p = x.es_alloc(bytes.length);
  new Uint8Array(x.memory.buffer, p, bytes.length).set(bytes);
  for (const [rpm, throttle] of cases) {
    const h = x.es_new(p, bytes.length, 0, rpm);
    assert(h);
    if (rpm) assert(x.es_bake_hold(h, rpm));
    x.es_set_listener(h, 2);
    const count = rpm ? 20 : 65;
    const samples = new Float32Array(count * n * 2), trace = [];
    for (let i = -15; i < count; i++) {
      const command = rpm ? throttle : i < 8 ? 0 : i < 21 ? .18 : i < 30 ? 0 : i < 45 ? 1 : 0;
      x.es_set_throttle(h, command);
      x.es_process(h, out, n);
      if (i < 0) continue;
      samples.set(new Float32Array(x.memory.buffer, out, n*2), i*n*2);
      trace.push(x.es_rpm(h));
    }
    assert(samples.every(v => Number.isFinite(v) && Math.abs(v) <= 1));
    const prefix = path.join(dir, rpm ? rpm+'-'+Math.round(throttle*100) : 'free');
    fs.writeFileSync(prefix+'-'+version+'.f32', Buffer.from(samples.buffer));
    fs.writeFileSync(prefix+'-'+version+'.json', JSON.stringify(trace));
    x.es_drop(h);
  }
  x.es_free(p, bytes.length);
}
