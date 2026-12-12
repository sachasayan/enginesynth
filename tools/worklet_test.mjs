// Exercise the real worklet processor and Wasm without an audio device.
// Run from any directory with node tools/worklet_test.mjs.
import { strict as assert } from 'node:assert';
import fs from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const module = await WebAssembly.compile(fs.readFileSync(new URL('../live/engsim.wasm', import.meta.url)));
let Processor;
vm.runInNewContext(fs.readFileSync(new URL('../live/worklet.js', import.meta.url), 'utf8'), {
  sampleRate: 48000, performance,
  registerProcessor(_name, ctor) { Processor = ctor; },
  AudioWorkletProcessor: class {
    messages = [];
    port = { postMessage: m => this.messages.push(m) };
  },
});

function session(engine, throttle = 0, quality = 0) {
  const p = new Processor({ processorOptions: { module } });
  function swap(name) {
    const req = new TextEncoder().encode(JSON.stringify({ engine: name }));
    p.message({ type: 'new', id: 1, req, quality, throttle });
  }
  function block(n = 128, channels = 2) {
    const out = Array.from({ length: channels }, () => new Float32Array(n));
    assert.equal(p.process([], [out]), true);
    for (const channel of out) assert.ok(channel.every(Number.isFinite));
    return out;
  }
  swap(engine);
  return { p, swap, block };
}

test('engine change continues the outgoing waveform before fading it', () => {
  const a = session('v8_cross', 0.6);
  const ref = session('v8_cross', 0.6);
  for (let i = 0; i < 100; i++) { a.block(); ref.block(); }
  a.swap('i4');
  const next = a.block(), old = ref.block();
  for (let c = 0; c < 2; c++) {
    assert.ok(Math.abs(old[c][0]) > 0.1);
    assert.equal(next[c][0], old[c][0]);
  }
  a.swap('single');
  a.swap('v10_f1');
  a.swap('missing');
  assert.equal(a.p.messages.at(-1).type, 'error');
  for (let i = 0; i < 15; i++) a.block();
  assert.ok(a.block()[0].some(x => Math.abs(x) > 1e-4));
});

test('large and irregular render quanta advance the same audio stream', () => {
  const a = session('single'), b = session('single');
  const actual = a.block(2137);
  for (const [offset, n] of [[0, 1000], [1000, 1024], [2024, 113]]) {
    const expected = b.block(n);
    for (let c = 0; c < 2; c++) assert.deepEqual(actual[c].subarray(offset, offset + n), expected[c]);
  }
  assert.ok(actual[0].some(x => x !== 0));
});

test('mono sums both channels at half gain', () => {
  const a = session('vtwin45', 0.6), b = session('vtwin45', 0.6);
  for (let i = 0; i < 6; i++) { a.block(1024, 1); b.block(1024); }
  const [mono] = a.block(1024, 1);
  const [l, r] = b.block(1024);
  assert.ok(l.some((v, i) => v !== r[i]));
  assert.ok(mono.every((v, i) => v === Math.fround((l[i] + r[i]) * 0.5)));
});

for (const quality of [0, 1]) {
  test('no full-scale impulse at an individual-throttle opening, quality ' + quality, () => {
    const { p, block } = session('i4_crossplane', 0, quality);
    for (let i = 0; i < 175; i++) block();
    p.message({ type: 'throttle', value: 0.55 });
    const [l] = block();
    const step = Math.max(...l.slice(1).map((x, i) => Math.abs(x - l[i])));
    assert.ok(step < 0.25, 'opening step ' + step);
    for (let i = 0; i < 10; i++) block();
    const f = p.messages.findLast(m => m.type === 'frame').frame;
    assert.ok(f[3] > 0.35, 'throttle must actually open');
  });
}

test('callback timing includes telemetry and resets on swaps', () => {
  const { p, block, swap } = session('single');
  let ms = 0;
  p.now = () => ms;
  const post = p.port.postMessage;
  p.port.postMessage = msg => {
    // Capture the structured-clone snapshot instead of the worklet's live counters.
    post(structuredClone(msg));
    if (msg.type === 'frame') ms += 4;
  };
  p.resetStats();
  for (let i = 0; i < 375; i++) block();
  const stats = p.messages.find(m => m.type === 'stats');
  const frames = p.messages.filter(m => m.type === 'frame').length;
  assert.ok(frames > 0 && frames < 375);
  assert.equal(stats.maxMs, 4);
  assert.equal(stats.overBudget, frames);
  assert.equal(stats.load, 4 * frames / 1000);
  assert.equal(stats.histogram.reduce((a, b) => a + b), 375);
  assert.equal(stats.histogram[0], 375 - frames);
  block();
  swap('i4');
  assert.equal(p.frames, 0);
  assert.equal(p.busy, 0);
  assert.equal(p.histogram.some(Boolean), false);
  assert.equal(p.messages.at(-1).buildMs, 0);
});
