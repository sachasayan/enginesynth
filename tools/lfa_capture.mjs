// node tools/lfa_capture.mjs output-stem path-to-wasm [free|pull|cabin]
import fs from 'node:fs';
import assert from 'node:assert/strict';

const [, , stem, wasm, mode = 'pull'] = process.argv;
assert(['pull', 'free', 'cabin'].includes(mode));
const {instance: {exports: x}} = await WebAssembly.instantiate(fs.readFileSync(wasm), {});
const bytes = new TextEncoder().encode(JSON.stringify({engine: 'lexus_1lr_gue'}));
const p = x.es_alloc(bytes.length), frames = 96, out = x.es_alloc(frames * 8);
new Uint8Array(x.memory.buffer, p, bytes.length).set(bytes);
const h = x.es_new(p, bytes.length, 0, 0);
assert(h);
if (mode === 'cabin') x.es_set_listener(h, 3);
const data = [], rpm = [];
const blips = [[.6,.94,.63], [1.65,2,.8], [2.94,3.27,.9], [5.3,5.7,.92]];
for (let i = -800; i < 4000; i++) {
  const t = i / 500;
  if (mode !== 'free') {
    // Interpolate the estimated fifth crank order across the sustained pull.
    const freq = [120,148,173,205,240,278,321,367,415,458,507,556,608,656,705,590,470];
    const j = Math.max(0, Math.floor(2*t)), f = Math.max(0, 2*t-j);
    assert(x.es_bake_hold(h, 12*((1-f)*freq[j]+f*freq[j+1])));
    x.es_set_throttle(h, t < 0 ? .12 : t < 7.1 ? 1 : 0);
  } else {
    x.es_set_throttle(h, blips.find(([a,b]) => t >= a && t < b)?.[2] ?? 0);
  }
  x.es_process(h, out, frames);
  if (i >= 0) {
    data.push(Buffer.from(new Uint8Array(x.memory.buffer, out, frames*8)));
    rpm.push(x.es_rpm(h));
  }
}
fs.writeFileSync(stem+'.json', JSON.stringify(rpm));
fs.writeFileSync(stem+'.f32', Buffer.concat(data));
x.es_drop(h);
