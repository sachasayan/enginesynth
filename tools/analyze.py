"""Inspect a render and plot its spectrum."""
import argparse
import csv
import json
from pathlib import Path
import struct
import subprocess
import sys

import numpy as np


def wav(path):
    """Read the renderer's two little-endian WAV formats."""
    with path.open('rb') as f:
        header = f.read(44)
        fmt, channels, rate = struct.unpack_from('<HHI', header, 20)
        dtype = {3: '<f4', 1: '<i2'}[fmt]
        x = np.fromfile(f, dtype=dtype).astype(np.float64).reshape(-1, channels)
    if fmt == 1:
        x /= 32768
    return x, rate


def db(value):
    return 20 * np.log10(max(value, 1e-12))


def rms(x):
    return np.sqrt(np.mean(x * x))


def spectrum(exhaust, rate, t, rpm, start, meta, cylinders):
    # The eccentric shaft makes three turns per chamber cycle on a rotary.
    # Count chambers from the spec, not rotors, for firing frequency.
    cycle = meta.get('cycle_deg', 720)
    chambers = len(meta.get('spec', {}).get('firing', [])) or cylinders
    if not chambers:
        sys.exit('provide a cylinder count for a legacy render without a spec')
    a = round(start * rate)
    if start < 0 or len(exhaust) - a < 4:
        sys.exit('spectrum start must leave at least four samples in the render')
    seg = exhaust[a:a + rate // 2]
    # Sum channel powers, so opposite-phase banks cannot cancel in a downmix.
    fft = np.fft.rfft(seg * np.hanning(len(seg))[:, None], axis=0)
    power = (np.abs(fft) ** 2).sum(axis=1)
    f = np.fft.rfftfreq(len(seg), 1 / rate)
    r = np.interp((a + len(seg) / 2) / rate, t, rpm)
    fc = r * 6 / cycle
    print(f'\nspectrum at t={start}s, {r:.0f} rpm: cycle {fc:.1f} Hz, firing {fc * chambers:.1f} Hz')
    if not power.any() or fc <= 0:
        print('no measurable firing orders')
        return
    seen = []
    for i in np.argsort(power)[::-1]:
        if all(abs(f[i] - s) > 6 for s in seen):
            seen.append(f[i])
            print(f'  {f[i]:7.1f} Hz  order {f[i]/fc:5.2f} x cycle   {db(np.sqrt(power[i]/power.max())):6.1f} dB')
        if len(seen) >= 10:
            break
    bands = [(20, 100), (100, 300), (300, 1000), (1000, 3000), (3000, 8000), (8000, 20000)]
    for lo, hi in bands:
        share = power[(f >= lo) & (f < hi)].sum() / power.sum()
        print(f'  {lo:5}-{hi:5} Hz  {db(np.sqrt(share)):6.1f} dB')


def reconstruction_peak(mix, rate):
    """Independent 4x check on the delivered PCM, including quantization."""
    from scipy.signal import resample_poly
    peak = overs = 0
    for i in range(0, len(mix), rate):
        # Keep enough overlap for the resampler's filter on both sides.
        begin, end = max(0, i - 32), min(len(mix), i + rate)
        y = resample_poly(mix[begin:end + 32], 4, 1, axis=0, window=('kaiser', 9))
        level = np.abs(y[4 * (i - begin):4 * (end - begin)]).max(axis=1)
        peak = max(peak, level.max())
        overs += np.count_nonzero(level > 1)
    print(f'estimated 4x reconstruction peak {db(peak):.2f} dBFS, {overs} instants above full scale')


def main(d, start=None, cylinders=None, peaks=False):
    with (d / 'log.csv').open() as f:
        log = list(csv.DictReader(f))
    t, rpm, torque = [np.array([float(r[k]) for r in log]) for k in ('t', 'rpm', 'torque')]
    paths = ['stem_exhaust', 'stem_intake', 'stem_block', 'mix']
    files = [wav(d / (name + '.wav')) for name in paths]
    if len({(len(x), sr) for x, sr in files}) != 1 or not len(files[0][0]):
        sys.exit('empty or mismatched WAVs')
    rate = files[0][1]
    ex, it, bl, mix = [x for x, sr in files]
    for name, (x, _) in zip(paths, files):
        if not np.isfinite(x).all():
            sys.exit(f'non-finite samples in {name}')
    print(f'{len(mix)} frames at {rate} Hz, all four WAVs finite')
    print(f'mix peak {db(abs(mix).max()):.2f} dBFS, RMS {db(rms(mix)):.2f} dBFS, '
          f'DC {db(abs(mix.mean(axis=0)).max()):.1f} dBFS, '
          f'edge peak {db(abs(mix[[0, -1]]).max()):.1f} dBFS')
    if len(mix) > 1:
        delta = np.max(abs(np.diff(mix, axis=0)), axis=1)
        print(f'largest sample step {delta.max():.4f} at {delta.argmax()/rate:.6f} s, '
              f'first 64 steps {db(delta[:64].max()):.1f} dBFS')
    if peaks:
        reconstruction_peak(mix, rate)
    print('   t    rpm  torque  ex dB  in dB  blk dB')
    for i in range(0, len(t), max(1, len(t) // 16)):
        a = round(t[i] * rate)
        if a >= len(ex):
            continue
        levels = (db(rms(x[a:a + rate // 4]) / 2e-5) for x in (ex, it, bl))
        print(f'{t[i]:5.2f} {rpm[i]:6.0f} {torque[i]:7.1f}', *(f'{level:6.1f}' for level in levels))
    if start is not None:
        path = d / 'telemetry.json'
        meta = json.loads(path.read_text()) if path.exists() else {}
        spectrum(ex, rate, t, rpm, start, meta, cylinders)
    subprocess.run(['ffmpeg', '-y', '-loglevel', 'error', '-i', d / 'mix.wav', '-lavfi',
                    'showspectrumpic=s=1400x500:legend=1:scale=log:fscale=log:start=20:stop=16000',
                    '-frames:v', '1', '-update', '1', d / 'spectrogram.png'], check=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('start', type=float, nargs='?', help='spectrum start in seconds')
    parser.add_argument('cylinders', type=int, nargs='?', help='fallback for old renders without a spec')
    parser.add_argument('--peaks', action='store_true', help='check intersample peaks with SciPy')
    args = parser.parse_args()
    main(args.directory, args.start, args.cylinders, args.peaks)
