// Compare the shipping Wasm with a saved reference, stopping at the first mismatch.
// node tools/live_equivalence.mjs previous.wasm [--heavy] [--drive] [engine ...]
import fs from 'node:fs';
import assert from 'node:assert/strict';

const [, , reference, ...args] = process.argv;
assert(reference, 'Supply a previous engsim.wasm as the first argument');
const drive = args.includes('--drive'), quality = Number(args.includes('--heavy'));
const modules = await Promise.all([reference, new URL('../live/engsim.wasm', import.meta.url)]
  .map(async file => (await WebAssembly.instantiate(fs.readFileSync(file), {})).instance.exports));
function presets(x) {
  // The first lookup can grow Wasm memory and invalidate earlier views.
  const ptr = x.es_presets_ptr(), len = x.es_presets_len();
  return JSON.parse(Buffer.from(x.memory.buffer, ptr, len).toString()).map(p => p.name);
}
const names = args.filter(a => a !== '--drive' && a !== '--heavy');
if (!names.length) {
  assert.deepEqual(presets(modules[0]), presets(modules[1]), 'preset list changed');
  names.push(...(drive ? ['gm_ls9', 'dodge_viper_84_v10', 'w16'] : presets(modules[0])));
}

const frames = 128, bytes = frames * 2 * Float32Array.BYTES_PER_ELEMENT;
function session(x, engine) {
  const req = new TextEncoder().encode(JSON.stringify({ engine }));
  const p = x.es_alloc(req.length);
  new Uint8Array(x.memory.buffer, p, req.length).set(req);
  const l = x.es_new(p, req.length, quality, 0);
  x.es_free(p, req.length);
  assert(l, 'Could not build ' + engine);
  const out = x.es_alloc(bytes);
  if (drive) {
    x.es_set_liftoff_pops(l, 0.7);
    x.es_set_overrun_fuel(l, 1);
  }
  x.es_set_drive(l, 1);
  x.es_set_auto(l, 1);
  return {
    step(i) {
      const throttle = drive ? (i < 100 ? 0 : i < 200 ? 0.65 : i < 300 ? 0 : i < 1800 ? 1 : 0)
        : Number(i >= 12 && i < 48);
      x.es_set_throttle(l, throttle);
      if (drive) x.es_set_brake(l, Number(i >= 1950));
      x.es_process(l, out, frames);
      // Compare views immediately, before either session advances again.
      return {
        stereo: Buffer.from(x.memory.buffer, out, bytes),
        telemetry: Buffer.from(x.memory.buffer, x.es_frame_ptr(l), 4 * x.es_frame_len(l)),
        sequence: x.es_frame_seq(l), rpm: x.es_rpm(l),
      };
    },
    close() { x.es_free(out, bytes); x.es_drop(l); },
  };
}

const count = drive ? 2250 : 72;
for (const engine of names) {
  const [before, after] = modules.map(x => session(x, engine));
  for (let i = 0; i < count; i++) {
    const a = before.step(i), b = after.step(i);
    for (const key of ['stereo', 'telemetry', 'sequence', 'rpm']) {
      assert(Buffer.isBuffer(a[key]) ? a[key].equals(b[key]) : Object.is(a[key], b[key]),
        engine + ' block ' + i + ' differs in ' + key);
    }
  }
  before.close();
  after.close();
}
console.log(names.length, quality ? 'Heavy' : 'Light', 'presets matched for', count, 'blocks each');
