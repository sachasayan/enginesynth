// node tools/listener_capture.mjs module.wasm output-directory original|revised
import fs from 'node:fs';
import assert from 'node:assert/strict';
const [, , file, dir, version] = process.argv;
assert(['original', 'revised'].includes(version));
fs.mkdirSync(dir, { recursive: true });
const { instance: { exports: x } } = await WebAssembly.instantiate(fs.readFileSync(file), {});
const n = 4800, out = x.es_alloc(n * 8);
for (const engine of ['v8_cross', 'honda_b18c5', 'porsche_911_77_rs', 'honda_k20c1']) {
  const req = new TextEncoder().encode(JSON.stringify({engine, overrides: {}}));
  const p = x.es_alloc(req.length);
  new Uint8Array(x.memory.buffer, p, req.length).set(req);
  const takes = version === 'original' ? [version] : [version, 'rear', 'bay', 'cabin'];
  for (const [position, label] of takes.entries()) {
    const h = x.es_new(p, req.length, 0, 3500);
    assert(h && x.es_bake_hold(h, 3500));
    if (position) x.es_set_listener(h, position);
    const result = new Float32Array(90 * n * 2);
    for (let i = 0; i < 90; i++) {
      x.es_set_throttle(h, i >= 30 && i < 60 ? 1 : .1);
      x.es_process(h, out, n);
      result.set(new Float32Array(x.memory.buffer, out, n * 2), i * n * 2);
    }
    assert(result.every(v => Number.isFinite(v) && Math.abs(v) <= 1));
    fs.writeFileSync(`${dir}/${engine}-${label}.f32`, Buffer.from(result.buffer));
    x.es_drop(h);
  }
  x.es_free(p, req.length);
}
