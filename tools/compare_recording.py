"""Compare two steady, matched engine excerpts. Band and order powers are relative to 30 Hz–12 kHz."""
import argparse
from math import gcd

import numpy as np
from scipy.io import wavfile
from scipy.signal import resample_poly, welch


def measure(path, firing_hz):
    rate, raw = wavfile.read(path)
    if rate < 32000 or len(raw) < rate or raw.ndim > 2:
        raise ValueError(f'{path} needs at least one second at 32 kHz or higher')
    x = raw.astype(float).reshape(len(raw), -1)
    x -= x.mean(axis=0)
    if not np.isfinite(x).all() or not np.any(x):
        raise ValueError(f'{path} has invalid or silent audio')
    d = gcd(rate, 48000)
    x = resample_poly(x, 48000 // d, rate // d, axis=0)
    f, power = welch(x, 48000, nperseg=48000, axis=0)
    power = power.mean(axis=1)

    def band(a, b):
        return power[(f >= a) & (f < b)].sum()

    total = band(30, 12000)
    if total <= 0:
        raise ValueError(f'{path} has no in-band energy')
    result = {'Crest factor': 20 * np.log10(abs(x).max() / np.mean(x*x)**.5)}
    edges = (30, 125, 250, 500, 1000, 2000, 4000, 8000, 12000)
    windows = {f'{a}–{b} Hz': (a, b) for a, b in zip(edges, edges[1:])}
    for order in range(1, 9):
        centre = firing_hz * order
        width = max(3, centre * .02)
        if centre - width >= 30 and centre + width <= 12000:
            windows[f'Firing × {order}'] = (centre - width, centre + width)
    for label, bounds in windows.items():
        result[label] = 10 * np.log10(max(1e-12, band(*bounds) / total))
    return len(x), result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('recording')
    parser.add_argument('simulation')
    parser.add_argument('--rpm', type=float, required=True)
    parser.add_argument('--fires-per-rev', type=float, required=True,
                        help='Average combustion events per crank revolution')
    args = parser.parse_args()
    if not all(np.isfinite(v) and v > 0 for v in (args.rpm, args.fires_per_rev)):
        parser.error('Specify positive RPM and firing rate')
    hz = args.rpm * args.fires_per_rev / 60
    n, ref = measure(args.recording, hz)
    m, sim = measure(args.simulation, hz)
    if abs(m-n) > 1:
        parser.error('Trim both WAVs to the same duration')
    print(f'{"Metric (dB)":18} {"Recording":>10} {"Simulated":>10} {"Sim − rec":>10}')
    for label, value in ref.items():
        print(f'{label:18} {value:10.2f} {sim[label]:10.2f} {sim[label]-value:+10.2f}')
