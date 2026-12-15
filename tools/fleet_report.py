"""Run with the folder containing base/ and revised/ fleet_audio renders."""
import csv
import json
import sys
from html import escape
from pathlib import Path

import numpy as np
from scipy.io import wavfile

from exhaust_study import loudness
from listening_report import player

root = Path(sys.argv[1])
defs = Path(__file__).resolve().parents[1]/'engines/defs'
names = (defs/'ORDER').read_text().split()
pages = {'Highlights': ['cadillac_v16_452', 'buick_320_straight8', 'gm_ls3', 'w16',
                        'kawasaki_h2_750', 'twostroke_twin', 'lexus_1lr_gue', 'dodge_hellcat_62']}
groups, rows, metrics = {}, {}, []


def db(power):
    return 10*np.log10(np.maximum(1e-20, power))


def measure(y):
    # Relative to each engine's sustained pull. Preserve stereo power.
    energy = y.astype(float)**2
    windows = db(energy.reshape(-1, 240, 2).mean(axis=(1, 2)))
    pull = np.median(windows[110:320])
    x = y[24000:84000].reshape(-1, 2400, 2)
    power = np.sum(abs(np.fft.rfft(x*np.hanning(2400)[None, :, None], axis=1))**2, axis=(0, 2))
    return [db(energy.mean()), db(energy.max()), pull,
            max(windows[70:78])-pull, max(windows[356:364])-pull,
            db(power[100:].sum()/power.sum()), 100*np.mean(energy > .9**2)]


def prepare(name):
    spec = json.loads((defs/f'{name}.json').read_text())
    title = spec['label']
    n = len(spec['firing'])
    category = ('Rotary & two-stroke' if spec.get('kind') in ('wankel', 'two_stroke') else
                '1–3 cylinders' if n <= 3 else '4 cylinders' if n == 4 else
                '5–6 cylinders' if n <= 6 else '7–8 cylinders' if n <= 8 else '10+ cylinders')
    pages.setdefault(category, []).append(name)
    signals, raw = {}, []
    for version, folder in [('Original', 'base'), ('Revised', 'revised')]:
        rate, y = wavfile.read(root/folder/f'{name}.wav')
        if rate != 48000 or y.shape != (120000, 2) or not np.isfinite(y).all() or not np.any(y):
            raise ValueError(f'Invalid render for {name} in {folder}')
        signals[version] = y
        raw.append(measure(y))
        metrics.append([name, version, *raw[-1]])
    same = np.array_equal(*signals.values())
    if same:
        signals = {'Identical': signals['Original']}
    status = 'Identical' if same else 'Outlet' if spec.get('chamber') else 'Throttle'
    levels = {}
    for key, y in signals.items():
        ramp = np.linspace(0, 1, 480)[:, None]
        y[:480] *= ramp
        y[-480:] *= ramp[::-1]
        levels[key] = loudness(y)
    target = min(-22, *(levels[k]-db(abs(y).max()**2)-2 for k, y in signals.items()))
    versions, gains = {}, []
    for key, y in signals.items():
        gain = target-levels[key]
        path = root/f'{name}-{key}.wav'
        wavfile.write(path, rate, np.rint(y*10**(gain/20)*32767).astype('<i2'))
        versions[key] = path
        gains.append(f'{key} {gain:+.1f} dB')
    clip = dict(title='Pull and lift', loop=True, versions=versions, stat=['Target LUFS', f'{target:.1f}'],
                note=f'{category} · {status} · Playback gain '+' / '.join(gains))
    groups[name] = dict(id=name, title=title, clips=[clip])
    cells = ''.join(f'<td>{a:.1f}</td>' if same else f'<td>{a:.1f} → {b:.1f}</td>'
                    for a, b in zip(raw[0][3:6], raw[1][3:6]))
    rows[name] = (f'<tr><th><button data-cue="{escape(name)}">{escape(title)}</button></th>'
                  f'<td>{status}</td>{cells}</tr>')
    return status


statuses = [prepare(n) for n in names]
with (root/'measurements.csv').open('w', newline='') as out:
    writer = csv.writer(out)
    writer.writerow(['engine', 'version', 'rms_dBFS', 'peak_dBFS', 'pull_dBFS', 'opening_dB',
                     'lift_dB', 'above_2kHz_dB', 'samples_over_90_percent'])
    writer.writerows(metrics)

paths = {key: 'index.html' if i == 0 else f'group-{i}.html' for i, key in enumerate(pages)}
for title, engines in pages.items():
    links = ' '.join(f'<a href="{path}">{key}</a>' if key != title else f'<b>{key}</b>'
                     for key, path in paths.items())
    html = '''<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>EngineSynth · Library review</title>
<style>
body{max-width:1060px;margin:4vh auto;padding:0 14px 4rem;background:#f6f5ef;color:#123435;font:16px/1.55 system-ui}
h1,h2{line-height:1.1;letter-spacing:-.035em}h1{font-size:clamp(34px,5vw,54px);margin:.3em 0}
h2{margin-top:1.5em}small{font:bold 12px monospace;letter-spacing:.12em;color:#27665b}
nav{display:flex;gap:.45em 1.2em;flex-wrap:wrap;font-size:14px;margin:1em 0}
p{max-width:86ch}table{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums;font-size:14px}
th,td{text-align:right;padding:.6em;white-space:nowrap}th:first-child{text-align:left;white-space:normal;min-width:170px}
tr{border-bottom:1px solid #abc4bb}section{overflow:auto}a,th button{color:#14685d}
th button{border:0;font:inherit;background:none;cursor:pointer;text-decoration:underline;text-align:left;padding:0}
#listen #tracks{max-width:100%;min-width:0}
</style>'''
    html += f'''<small>ENGINESYNTH / {len(names)} PRESETS / LIVE AUDIO</small>
<h1>{title}</h1><nav>{links}</nav>
<p>Open throttle at <b>0.35 s</b>, lift at <b>1.78 s</b>. Press 1 for Original and 2 for Revised.
Select an engine below or browse by family. Identical renders share one take.</p>'''
    html += player([groups[n] for n in engines])
    html += f'''<p>Across the library, {statuses.count('Throttle')} pulls triggered the short peak control on
shared intakes, {statuses.count('Outlet')} expansion-chamber engines received gentler high-frequency
roll-off, and {statuses.count('Identical')} runs matched sample for sample.</p>
<h2>Raw measurements · dB</h2>
<p>The first two numbers compare opening and lift with the same engine under power.
Each uses the loudest 5 ms in the first 40 ms after the command, relative to the median 5 ms
level from 0.55 to 1.60 s. The last column shows the share of energy above 2 kHz from
0.50 to 1.75 s. Arrows run from Original to Revised. These numbers help locate changes.
They do not score realism.</p>
<section><table><tr><th>Play engine</th><th>Change</th><th>Opening</th><th>Lift</th><th>Above 2 kHz</th></tr>'''
    html += ''.join(rows[n] for n in engines)
    html += '''</table></section><p><a href="measurements.csv">Download raw results for all engines</a></p>
<p>Native live renderer · Light quality · Balanced. Each engine follows the same commands across
versions with speed forced up to 91% of its own redline. The player matches integrated loudness
within each comparison. Its meters and downloads include one fixed gain and 10 ms edge fades.
The table and CSV use unadjusted output.</p></html>'''
    (root/paths[title]).write_text(html)
    print(title, len(engines), flush=True)
