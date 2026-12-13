import { bake } from './bake.js';
import { zip } from './pack-format.js';

async function read(url) {
  const response = await fetch(url);
  if (!response.ok) throw Error('Failed to fetch ' + url);
  return response;
}
self.onmessage = async ({ data }) => {
  try {
    const [bytes, player, instructions] = await Promise.all([
      read('./engsim.wasm').then(r => r.arrayBuffer()),
      read('./pack-player.js').then(r => r.text()),
      read('./pack-guide.txt').then(r => r.text()),
    ]);
    const { instance } = await WebAssembly.instantiate(bytes, {});
    const { files, manifest } = bake(instance.exports, data, progress => self.postMessage({ progress }));
    files.set('pack-player.js', player);
    files.set('README.txt', instructions);
    self.postMessage({ archive: zip(files), events: Object.keys(manifest.events), loops: Object.values(manifest.loops).flat().length });
  } catch (e) {
    self.postMessage({ error: e.message });
  }
};
