// node tools/pack_test.mjs [engine ...]     Run against the shipped Wasm.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { bake, grid, loop, rally } from '../live/bake.js';
import { rate, zip } from '../live/pack-format.js';
import { loadEnginePack } from '../live/pack-player.js';
const file = name => readFileSync(new URL('../live/' + name, import.meta.url));
const { instance: { exports: x } } = await WebAssembly.instantiate(file('engsim.wasm'));
const p = x.es_presets_ptr();
const presets = JSON.parse(Buffer.from(x.memory.buffer, p, x.es_presets_len()));
for (const { idle, redline } of presets) {
  for (const points of Object.values(grid(idle, redline))) {
    assert(points.every((r, i) => r >= idle && r <= redline && (!i || r > points[i-1])));
  }
}
// The splice must be adjacent samples, even with incoherent stereo.
const signal = Float32Array.from({length: 500}, (_, i) => Math.sin(i * .13));
const take = loop(signal, 200, 50);
assert.deepEqual([...take.slice(-2), ...take.slice(0, 2)], [...signal.slice(398, 402)]);
assert.deepEqual(take.slice(98), signal.slice(98,400));

// Run the packaged module against the actual bank, with no audio device.
async function checkPlayer(files, manifest) {
  const shots = [], sources = [];
  const param = () => ({ setTargetAtTime(value) { assert(Number.isFinite(value)); } });
  const ctx = {
    decodeAudioData: async name => name,
    createGain: () => ({ gain: param(), connect() {}, disconnect() {} }),
    createBufferSource: () => ({
      playbackRate: param(), connect() {},
      start() { sources.push(this); if (!this.loop) shots.push(this.buffer); },
      stop() { this.stopped = true; },
    }),
  };
  const oldFetch = globalThis.fetch;
  globalThis.document = {baseURI: 'https://example.invalid/'};
  globalThis.fetch = async url => {
    const name = url.pathname.slice(1);
    return {ok: files.has(name), json: () => JSON.parse(files.get(name)), arrayBuffer: () => name};
  };
  let player;
  try { player = await loadEnginePack(ctx, 'engine.json'); }
  finally { globalThis.fetch = oldFetch; delete globalThis.document; }
  for (let frame = 0; frame < 150; frame++) {
    const pedal = Math.max(0, Math.min(1, frame / 12, (110 - frame) / 12));
    player.update(manifest.redline * .8, pedal, frame / 60);
  }
  for (const event of Object.values(manifest.events)) {
    assert.equal(shots.filter(s => s === event.file).length, 1, event.file);
  }
  assert.equal(shots.length, Object.keys(manifest.events).length);
  assert(sources.some(s => s.loop && !s.stopped));
  player.dispose();
  player.update(player.idle, 1, 3);
  assert(sources.every(s => s.stopped));
}

const engines = process.argv.length > 2 ? process.argv.slice(2) : ['single', 'audi_rr_20v_turbo'];
for (const engine of engines) {
  const req = { engine, quality: 'light', overrides: {} };
  if (engine === 'single') { req.overrides.muffler_len = 0; req.liftoffPops = .5; }
  const { files, manifest: m } = bake(x, req);
  assert.equal(m.engine, engine);
  assert.deepEqual(JSON.parse(files.get('audio/engine/layers.json')), rally);
  assert(files.has('audio/engine/idle.wav'));
  for (const [key, rpms] of Object.entries(rally)) {
    for (const r of rpms) assert(files.has('audio/engine/' + key + '_' + r + '.wav'));
  }
  assert.equal(m.loops.on.length, 9);
  assert.equal(m.loops.off.length, 5);
  assert.equal(m.loops.idle.length, 1);
  assert(m.events.tip);
  if (engine === 'single') assert(m.events.overrun);
  if (m.valve === 'vent') assert(m.events.bov && !m.events.recirc);
  if (m.valve === 'recirc') assert(m.events.recirc && !m.events.bov);
  if (m.induction === 'turbo') assert.equal(m.loops.building.length, 9);
  for (const item of [...Object.values(m.loops).flat(), ...Object.values(m.events)]) {
    const channels = item.file.startsWith('loops/') ? 2 : 1;
    assert.equal(files.get(item.file).length, 44 + item.frames * 2 * channels);
  }
  for (const [name, bytes] of files) {
    if (!name.endsWith('.wav')) continue;
    const data = Buffer.from(bytes);
    assert.equal(data.toString('ascii', 0, 4), 'RIFF');
    assert.equal(data.readUInt32LE(24), rate);
    const pcm = new Int16Array(bytes.buffer, 44), stride = data.readUInt16LE(22);
    let peak = 0, largest = 0;
    for (let i=0; i<pcm.length; i++) {
      peak = Math.max(peak, Math.abs(pcm[i]));
      if (i>=stride) largest = Math.max(largest, Math.abs(pcm[i]-pcm[i-stride]));
    }
    assert(peak > 0 && peak < 32767, name);
    for (let i=0; i<stride; i++) {
      assert(Math.abs(pcm[i]-pcm[pcm.length-stride+i]) <= largest * 1.1 + 2, 'seam ' + name);
    }
  }
  const archive = Buffer.from(await zip(files).arrayBuffer());
  assert.equal(archive.readUInt32LE(0), 0x04034b50);
  assert.equal(archive.readUInt16LE(archive.length-12), files.size);
  await checkPlayer(files, m);
  console.log('PASS', engine, m.cycle, 'degrees', files.size, 'assets');
}
