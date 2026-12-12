// Dedicated module worker. Share the compiled code, never the audio thread's
// memory or live engine. One instance covers all trials in a calibration.
import { measureSession } from './engine.js';

self.onmessage = async ({ data: { module, req, quality, trials } }) => {
  try {
    const x = new WebAssembly.Instance(module).exports;
    for (let i = 0; i < trials; i++) {
      const load = await measureSession(x, req, quality);
      self.postMessage({ load });
    }
  } catch {
    self.postMessage({ failed: true });
  }
};
