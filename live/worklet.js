// Audio-thread side of the engine synthesizer: runs the WebAssembly simulator and
// posts stroboscopic telemetry frames to the page.
class EngineProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super();
    this.x = new WebAssembly.Instance(options.processorOptions.module, {}).exports;
    this.cap = 1024;
    this.out = this.x.es_alloc(this.cap * 2 * 4);
    this.l = 0;
    this.outgoing = 0;
    this.fadeFrames = Math.round(0.005 * sampleRate);
    this.fadeLeft = 0;
    this.seq = -1;
    // test hook (LiveEngine.slow): extra copies of the engine whose output is thrown away
    this.slow = Math.max(1, (options.processorOptions && options.processorOptions.slow) | 0);
    this.shadows = [];
    this.preciseClock = typeof globalThis.performance?.now === 'function';
    this.histogram = new Uint32Array(5);
    this.resetStats();
    this.port.onmessage = (e) => this.message(e.data);
    this.port.postMessage({ type: 'ready' });
  }
  now() { return this.preciseClock ? performance.now() : Date.now(); }
  resetStats() {
    this.busy = this.frames = this.maxMs = this.overBudget = 0;
    this.histogram.fill(0);
    this.t0 = this.now();
  }
  bytes(ptr, len) { return new Uint8Array(this.x.memory.buffer, ptr, len).slice(); }
  message(m) {
    const x = this.x;
    switch (m.type) {
      case 'new': {
        const started = this.now();
        const p = x.es_alloc(m.req.length);
        new Uint8Array(x.memory.buffer, p, m.req.length).set(m.req);
        const l = x.es_new(p, m.req.length, m.quality, m.startRpm || 0);
        x.es_free(p, m.req.length);
        if (!l) { this.port.postMessage({ type: 'error', id: m.id, message: 'engine request rejected' }); break; }
        // Finish the outgoing waveform over 5 ms. A second swap during that
        // interval replaces only the engine that has not yet made a sound.
        if (this.outgoing) x.es_drop(this.l);
        else if (this.l) {
          this.outgoing = this.l;
          this.fadeLeft = this.fadeFrames;
        }
        this.l = l; this.seq = -1;
        for (const s of this.shadows) x.es_drop(s);
        this.shadows = [];
        for (let k = 1; k < this.slow; k++) {
          const q = x.es_alloc(m.req.length);
          new Uint8Array(x.memory.buffer, q, m.req.length).set(m.req);
          const s = x.es_new(q, m.req.length, m.quality, m.startRpm || 0);
          x.es_free(q, m.req.length);
          if (s) { x.es_set_throttle(s, 1); this.shadows.push(s); }
        }
        if (m.drive) x.es_set_drive(l, 1);
        if (m.brake) x.es_set_brake(l, m.brake);
        if (m.auto === false) x.es_set_auto(l, 0);
        x.es_set_throttle(l, m.throttle || 0);
        if (m.phi !== undefined) x.es_set_phi(l, m.phi);
        if (m.overrunFuel !== undefined) x.es_set_overrun_fuel(l, m.overrunFuel);
        if (m.limiter !== undefined) x.es_set_limiter(l, m.limiter === 'spark' ? 1 : 0);
        if (m.liftoffPops !== undefined) x.es_set_liftoff_pops(l, m.liftoffPops);
        if (m.blowoff != null && x.es_set_blowoff) x.es_set_blowoff(l, { none: 0, recirc: 1, vent: 2 }[m.blowoff]);
        x.es_set_listener(l, m.listener ?? 0);
        if (m.whistle != null && x.es_set_whistle) x.es_set_whistle(l, m.whistle);
        const header = this.bytes(x.es_header_ptr(l), x.es_header_len(l));
        const buildMs = this.now() - started;
        this.port.postMessage({ type: 'header', id: m.id, header, buildMs }, [header.buffer]);
        this.resetStats();
        break;
      }
      case 'throttle': if (this.l) x.es_set_throttle(this.l, m.value); break;
      case 'brake': if (this.l) x.es_set_brake(this.l, m.value); break;
      case 'drive': if (this.l) x.es_set_drive(this.l, m.value ? 1 : 0); break;
      case 'auto': if (this.l) x.es_set_auto(this.l, m.value ? 1 : 0); break;
      case 'shift': if (this.l) x.es_shift(this.l, m.value); break;
      case 'phi': if (this.l) x.es_set_phi(this.l, m.value); break;
      case 'overrunFuel': if (this.l) x.es_set_overrun_fuel(this.l, m.value); break;
      case 'liftoffPops': if (this.l) x.es_set_liftoff_pops(this.l, m.value); break;
      case 'blowoff': if (this.l && x.es_set_blowoff) x.es_set_blowoff(this.l, { none: 0, recirc: 1, vent: 2 }[m.value]); break;
      case 'listener': if (this.l) x.es_set_listener(this.l, m.value); break;
      case 'whistle': if (this.l && x.es_set_whistle) x.es_set_whistle(this.l, m.value); break;
      case 'limiter': if (this.l) x.es_set_limiter(this.l, m.value === 'spark' ? 1 : 0); break;
    }
  }
  process(inputs, outputs) {
    const out = outputs[0];
    if (!this.l || !out || !out.length) return true;
    const n = out[0].length, x = this.x;
    const t = this.now();
    const L = out[0], R = out[1];
    // Budget one engine step per frame even across a swap. Rust already
    // fades in each new session. Chunk larger quanta into the existing buffer.
    for (let base = 0; base < n;) {
      const count = Math.min(n - base, this.cap, this.fadeLeft || this.cap);
      for (const s of this.shadows) x.es_process(s, this.out, count);
      x.es_process(this.outgoing || this.l, this.out, count);
      if (this.samples?.buffer !== x.memory.buffer) {
        this.samples = new Float32Array(x.memory.buffer, this.out, this.cap * 2);
      }
      const v = this.samples;
      for (let i = 0; i < count; i++) {
        const u = this.fadeLeft ? (this.fadeLeft-- - 1) / (this.fadeFrames - 1) : 1;
        const gain = u * u * (3 - 2 * u);
        if (R) {
          L[base + i] = v[2 * i] * gain;
          R[base + i] = v[2 * i + 1] * gain;
        } else L[base + i] = (v[2 * i] + v[2 * i + 1]) * 0.5 * gain;
      }
      base += count;
      if (this.outgoing && !this.fadeLeft) {
        x.es_drop(this.outgoing);
        this.outgoing = 0;
      }
    }
    const seq = x.es_frame_seq(this.l);
    if (seq !== this.seq) {
      this.seq = seq;
      const f = new Float32Array(x.memory.buffer, x.es_frame_ptr(this.l), x.es_frame_len(this.l)).slice();
      this.port.postMessage({ type: 'frame', frame: f }, [f.buffer]);
    }
    // Report once per second of audio, sooner on overloaded devices.
    // Include telemetry copying and posting. These are compute overruns, not
    // observed dropouts. A coarse clock can round a short callback up by 1 ms.
    const end = this.now(), elapsed = Math.max(0, end - t), budget = n * 1000 / sampleRate;
    this.busy += elapsed;
    this.maxMs = Math.max(this.maxMs, elapsed);
    if (elapsed > budget + (this.preciseClock ? 0 : 1)) this.overBudget++;
    const ratio = elapsed / budget;
    this.histogram[ratio <= 0.5 ? 0 : ratio <= 1 ? 1 : ratio <= 1.5 ? 2 : ratio <= 2 ? 3 : 4]++;
    const wallNow = end - this.t0;
    this.frames += n;
    if (this.frames >= sampleRate || (wallNow >= 1000 && this.frames >= sampleRate / 10)) {
      this.port.postMessage({
        type: 'stats', load: this.busy / (this.frames / sampleRate * 1000), wall: wallNow,
        maxMs: this.maxMs, overBudget: this.overBudget, histogram: this.histogram.slice(),
        coarseClock: !this.preciseClock,
      });
      this.resetStats();
    }
    return true;
  }
}
registerProcessor('engine-synth', EngineProcessor);
