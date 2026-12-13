// No AudioContext here. The exporter owns a separate simulator in a worker.
import { rate, wav } from './pack-format.js';

export const rally = { on: [3000, 3500, 4500, 5500, 6500, 7200], off: [3800, 5000, 6500] };
const ramp = x => .5 - .5 * Math.cos(Math.PI * Math.min(1, x));
const json = value => JSON.stringify(value, null, 2) + '\n';

// Blend a cycle-aligned continuation into the head. Across the file boundary
// the samples are neighbours from the same take, including both stereo channels.
export function loop(pcm, frames, overlap) {
  const y = pcm.slice(0, frames * 2);
  for (let i = 0; i < overlap; i++) {
    const w = ramp(i / (overlap - 1));
    for (let c = 0; c < 2; c++) {
      const j = i * 2 + c;
      y[j] = pcm[j + frames * 2] * (1 - w) + pcm[j] * w;
    }
  }
  return y;
}

// Rally's original player hard-codes its reference pitches. Convert a nearby
// native loop to those pitches offline. A circular windowed sinc keeps the seam
// periodic and limits aliasing when a reference lies above an engine's redline.
function tune(samples, ratio) {
  const n = samples.length / 2, m = Math.round(n / ratio);
  if (n === m) return samples;
  const y = new Float32Array(2 * m), cutoff = .94 * Math.min(1, m / n);
  const half = Math.ceil(10 / cutoff);
  for (let i = 0; i < m; i++) {
    const p = i * n / m;
    let sum = 0, l = 0, r = 0;
    for (let j = Math.floor(p) - half + 1; j <= Math.floor(p) + half; j++) {
      const d = p - j, a = Math.PI * d * cutoff;
      const w = (a === 0 ? 1 : Math.sin(a) / a) * (.5 + .5 * Math.cos(Math.PI * d / half));
      const k = ((j + n) % n) * 2;
      l += samples[k] * w; r += samples[k + 1] * w; sum += w;
    }
    y[i * 2] = l / sum; y[i * 2 + 1] = r / sum;
  }
  return y;
}

function session(x, request) {
  const bytes = new TextEncoder().encode(json(request));
  const p = x.es_alloc(bytes.length);
  new Uint8Array(x.memory.buffer, p, bytes.length).set(bytes);
  const h = x.es_new(p, bytes.length, request.quality === 'heavy' ? 1 : 0, 0);
  x.es_free(p, bytes.length);
  if (!h) throw Error('Could not load the selected engine and Workshop settings.');
  const { mixture, overrunFuel, liftoffPops, limiter, blowoff, whistle } = request;
  x.es_set_phi(h, mixture ?? 1);
  x.es_set_overrun_fuel(h, overrunFuel ?? 0);
  x.es_set_liftoff_pops(h, liftoffPops ?? 0);
  x.es_set_limiter(h, Number(limiter === 'spark'));
  if (blowoff != null) x.es_set_blowoff(h, ['none','recirc','vent'].indexOf(blowoff));
  if (whistle != null) x.es_set_whistle(h, whistle);
  return h;
}

function record(x, h, n, event = null) {
  const out = x.es_alloc(n * 8);
  try {
    if (event) x.es_bake_event(h, out, n, event === 'vent');
    else x.es_process(h, out, n);
    return new Float32Array(x.memory.buffer, out, n * 2).slice();
  } finally { x.es_free(out, n * 8); }
}

// Free-running idle has genuine combustion speed variation. Find a matching
// end using both channels, then measure the reference RPM over that interval.
function idleTake(x, h) {
  record(x, h, rate * 2);
  const chunk = 240, pcm = new Float32Array(rate * 3), speeds = [];
  for (let i = 0; i < pcm.length / 2; i += chunk) {
    pcm.set(record(x, h, chunk), 2 * i);
    speeds.push(x.es_rpm(h));
  }
  const overlap = 4800;
  let best = Infinity, frames = 0;
  for (let n = rate; n <= pcm.length / 2 - overlap; n += 2) {
    let e = 0;
    for (let i = 0; i < 2 * overlap; i += 32) {
      e += (pcm[i] - pcm[i + 2 * n]) ** 2 + (pcm[i+1] - pcm[i+1 + 2 * n]) ** 2;
    }
    if (e < best) { best = e; frames = n; }
  }
  const k = Math.round(frames / chunk);
  const rpm = speeds.slice(0, k).reduce((a,b) => a+b, 0) / k;
  if (!(rpm > 0 && Number.isFinite(rpm))) throw Error('Idle stalled. Check the Workshop settings.');
  return { rpm, samples: loop(pcm, frames, overlap) };
}

function shot(pair, channel, peak, seconds) {
  const y = new Float32Array(Math.round(seconds * rate));
  let max = 0;
  for (let i = 0; i < y.length; i++) {
    y[i] = pair[2*i + channel] * ramp(i / 144) * ramp((y.length - 1 - i) / 3840);
    max = Math.max(max, Math.abs(y[i]));
  }
  if (!Number.isFinite(max)) throw Error('Invalid transition audio');
  if (max < 1e-5) return null;
  return y.map(s => s * peak / max);
}

export function grid(idle, redline) {
  // Log spacing bounds the pitch shift between neighbours for different rev ranges.
  const high = Math.floor(redline * .995);
  const points = (n, low) => Array.from({length:n}, (_, i) =>
    Math.round(low * (high / low) ** (i / (n - 1))));
  return { on: points(9, idle * 1.15), off: points(5, idle * 1.4) };
}

export function bake(x, request, progress = () => {}) {
  const files = new Map();
  const run = fn => {
    const h = session(x, request);
    try { return fn(h); } finally { x.es_drop(h); }
  };
  const {spec, cycle_deg: cycle} = run(h => {
    const p = x.es_header_ptr(h), n = x.es_header_len(h);
    return JSON.parse(new TextDecoder().decode(new Uint8Array(x.memory.buffer, p, n)));
  });
  const {idle, redline, boost} = spec;
  const turbo = boost?.turbo, valve = turbo && (request.blowoff ?? turbo.bov);
  const bank = grid(idle, redline);
  const spool = turbo && (request.whistle ?? turbo.whistle) > 0;
  const manifest = { format: 'enginesynth-1', ...request, label: spec.label, idle, redline,
    rate, cycle, induction: boost?.kind || 'natural', valve: valve || 'none', loops: {}, events: {} };
  const samples = new Map();
  function add(kind, rpm, y) {
    const file = 'loops/' + kind + '_' + Math.round(rpm) + '.wav';
    files.set(file, wav(y, 2)); samples.set(file, y);
    (manifest.loops[kind] ??= []).push({ rpm, file, frames: y.length / 2 });
  }
  function effect(key, pair, channel, peak, length, rpm) {
    const y = shot(pair, channel, peak, length);
    if (!y) return;
    const file = 'events/' + key + '.wav';
    files.set(file, wav(y, 1));
    manifest.events[key] = { file, rpm, frames: y.length };
  }
  let done = 0;
  const step = label => progress({ label, done: done++, total: 17 });
  step('Settling idle');
  const atRest = run(h => idleTake(x, h));
  add('idle', atRest.rpm, atRest.samples);
  for (const kind of ['on','off']) {
    const loaded = kind === 'on';
    for (const rpm of bank[kind]) {
      step((loaded ? 'On throttle' : 'Off throttle') + ' · ' + rpm + ' rpm');
      run(h => {
        if (!x.es_bake_hold(h, rpm)) throw Error('Invalid dyno speed');
        const period = rate * cycle / (6 * rpm);
        const frames = Math.round(Math.max(4, Math.round(.75 * rate / period)) * period);
        const overlap = Math.min(Math.round(frames / 3), Math.round(Math.max(2400, period)));
        x.es_set_throttle(h, Number(loaded));
        const settle = Math.max(8, Math.ceil(rate * (turbo && loaded ? 1.55 : .62) / period));
        record(x, h, Math.round(settle * period));
        const pcm = record(x, h, frames + overlap);
        add(kind, rpm, loop(pcm, frames, overlap));
        // A fully spooled turbo at every RPM makes the whistle arrive too
        // early during a pull. Bake a second take without shaft noise so
        // playback can fade in the whistle as boost builds, using only WAVs.
        if (loaded && spool) {
          x.es_set_whistle(h, 0);
          record(x, h, Math.round(.06 * rate));
          add('building', rpm, loop(record(x, h, frames + overlap), frames, overlap));
          x.es_set_whistle(h, request.whistle ?? turbo.whistle);
        }
        // Capture events only after the matching bank point has settled.
        if (loaded && rpm === bank.on.at(-2)) {
          x.es_set_throttle(h, 0);
          const release = record(x, h, rate, valve === 'vent' ? 'vent' : 'lift');
          if (valve === 'vent') effect('bov', release, 0, .48, .9, rpm);
          else effect(valve === 'recirc' ? 'recirc' : 'lift', release, 0, .18, .38, rpm);
          if (request.liftoffPops > 0) effect('overrun', release, 1, .3, .8, rpm);
        }
        if (!loaded && rpm === bank.off[1]) {
          x.es_set_throttle(h, 1);
          effect('tip', record(x, h, Math.round(.24 * rate), 'tip'), 0, .18, .24, rpm);
        }
      });
    }
  }
  step('Preparing Rally Positano WAVs');
  const folder = 'audio/engine/';
  files.set(folder + 'layers.json', json(rally));
  for (const [kind, targets] of Object.entries({ idle: [1500], ...rally })) {
    for (const rpm of targets) {
      const nearest = manifest.loops[kind].reduce((a,b) =>
        Math.abs(Math.log(a.rpm / rpm)) < Math.abs(Math.log(b.rpm / rpm)) ? a : b);
      const name = kind === 'idle' ? 'idle' : kind + '_' + rpm;
      files.set(folder + name + '.wav', wav(tune(samples.get(nearest.file), rpm / nearest.rpm), 2));
    }
  }
  step('Packing WAVs and playback code');
  files.set('engine.json', json(manifest));
  return {files, manifest};
}
