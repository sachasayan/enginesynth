// PCM16 and uncompressed ZIP. Banks are small and audio doesn't benefit much from DEFLATE.
export const rate = 48000;
export function wav(samples, channels) {
  const bytes = new Uint8Array(44 + samples.length * 2);
  const v = new DataView(bytes.buffer);
  const tag = (at, text) => bytes.set(new TextEncoder().encode(text), at);
  tag(0, 'RIFF'); v.setUint32(4, bytes.length - 8, true);
  tag(8, 'WAVEfmt '); v.setUint32(16, 16, true);
  v.setUint16(20, 1, true); v.setUint16(22, channels, true);
  v.setUint32(24, rate, true); v.setUint32(28, rate * channels * 2, true);
  v.setUint16(32, channels * 2, true); v.setUint16(34, 16, true);
  tag(36, 'data'); v.setUint32(40, samples.length * 2, true);
  let peak = 0;
  for (const x of samples) peak = Math.max(peak, Math.abs(x));
  if (!Number.isFinite(peak) || peak < 1e-7) throw Error('Invalid or silent audio');
  const scale = 32767 * Math.min(1, .94 / peak);
  for (let i = 0; i < samples.length; i++) v.setInt16(44 + i * 2, Math.round(samples[i] * scale), true);
  return bytes;
}

const crcTable = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let i = 0; i < 8; i++) n = (n >>> 1) ^ (n & 1 ? 0xedb88320 : 0);
  return n;
});
export function zip(files) {
  const encoder = new TextEncoder(), local = [], central = [];
  let offset = 0, size = 0;
  for (const [path, value] of files) {
    const name = encoder.encode(path), data = typeof value === 'string' ? encoder.encode(value) : value;
    let crc = -1;
    for (const b of data) crc = (crc >>> 8) ^ crcTable[(crc ^ b) & 255];
    const record = new Uint8Array(46 + name.length), v = new DataView(record.buffer);
    v.setUint32(0, 0x02014b50, true);
    v.setUint16(4, 20, true); v.setUint16(6, 20, true);
    v.setUint16(8, 0x800, true); v.setUint16(14, 33, true); // UTF-8, 1980-01-01
    v.setUint32(16, ~crc, true);
    v.setUint32(20, data.length, true); v.setUint32(24, data.length, true);
    v.setUint16(28, name.length, true); v.setUint32(42, offset, true);
    record.set(name, 46);
    const header = record.slice(2, 32);
    new DataView(header.buffer).setUint32(0, 0x04034b50, true);
    local.push(header, name, data); central.push(record);
    offset += header.length + name.length + data.length;
    size += record.length;
  }
  const end = new DataView(new ArrayBuffer(22));
  end.setUint32(0, 0x06054b50, true);
  end.setUint16(8, central.length, true); end.setUint16(10, central.length, true);
  end.setUint32(12, size, true); end.setUint32(16, offset, true);
  return new Blob([...local, ...central, end], { type: 'application/zip' });
}
