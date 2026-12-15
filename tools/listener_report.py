"""Build an offline review from listener_capture.mjs output. Requires FFmpeg, SciPy and NumPy."""
from pathlib import Path
import re
import subprocess
import sys

import numpy as np
from scipy.io import wavfile
from listening_report import player

ROOT = Path(sys.argv[1])
DEST = Path(sys.argv[2])
ENGINES = {'v8_cross': 'Cross-plane V8', 'honda_b18c5': 'Honda B18C5',
           'porsche_911_77_rs': 'Porsche 911 RS', 'honda_k20c1': 'Honda K20C1 Turbo'}
RATE = 48000


def loudness(y):
    result = subprocess.run(['ffmpeg', '-hide_banner', '-f', 'f32le', '-ar', '48000', '-ac', '2',
                             '-i', '-', '-af', 'ebur128', '-f', 'null', '-'],
                            input=y.tobytes(), capture_output=True, check=True)
    return float(re.findall(r'I:\s+(-?[0-9.]+) LUFS', result.stderr.decode())[-1])


def clip(engine, title, labels):
    signals, levels, versions = {}, {}, {}
    for label, key in labels.items():
        y = np.fromfile(ROOT / f'{engine}-{key}.f32', '<f4').reshape(9 * RATE, 2)
        # Identical short boundary fades for the loop. No per-section adjustments.
        ramp = np.linspace(0, 1, 480)[:, None]
        y[:480] *= ramp
        y[-480:] *= ramp[::-1]
        signals[label] = y
        levels[label] = loudness(y)
    target = min(levels.values())
    gains = []
    for label, y in signals.items():
        db = target - levels[label]
        gains.append(f'{label} {db:+.1f} dB')
        path = ROOT / f'{engine}-{label.lower().replace(" ", "-")}.wav'
        wavfile.write(path, RATE, np.rint(y * 10**(db / 20) * 32767).astype('<i2'))
        versions[label] = path
    return dict(title=title, versions=versions, loop=True, stat=['Target LUFS', f'{target:.1f}'],
                note='Whole-take gains (EBU R128) · ' + ' / '.join(gains) + '. Both ends fade for 10 ms.')


groups, rows = [], []
for engine, name in ENGINES.items():
    groups.append(dict(title=name, id=engine, clips=[
        clip(engine, 'Load response', {'Original': 'original', 'Revised': 'revised'}),
        clip(engine, 'Listening position', {'Balanced': 'revised', 'Rear': 'rear', 'Engine bay': 'bay', 'Cabin': 'cabin'})]))
    for key in ('original', 'revised'):
        y = np.fromfile(ROOT / f'{engine}-{key}.f32', '<f4').reshape(9, -1)
        low, high, back = 10 * np.log10(np.mean(y[[2, 5, 8]]**2, axis=1))
        rows.append(f'<tr><td>{name}</td><td>{key.title()}</td><td>{low:.1f}</td><td>{high:.1f}</td>'
                    f'<td>{back:.1f}</td><td><b>{high-low:+.1f}</b></td></tr>')
DEST.parent.mkdir(parents=True, exist_ok=True)
DEST.write_text('''<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>EngineSynth · Listening tests</title>
<style>
body{max-width:1020px;margin:5vh auto;padding:0 14px 3rem;background:#f6f5ef;color:#123435;font:16px/1.55 system-ui}
h1,h2{line-height:1.1;letter-spacing:-.035em} h1{font-size:clamp(32px,5vw,56px);margin:.3em 0}
h2{margin-top:1.6em} small{font:bold 12px monospace;letter-spacing:.14em;color:#27665b}
p{max-width:78ch}table{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums}
th,td{text-align:right;padding:.5em;white-space:nowrap}th:first-child,td:first-child{text-align:left}
tbody tr:nth-child(odd){border-top:1px solid #abc4bb}section{overflow:auto}
@media(max-width:620px){#listen .takes{display:grid;grid-template-columns:1fr 1fr}table{font-size:13px}}
</style><small>ENGINESYNTH / LIVE AUDIO</small><h1>Throttle and perspective</h1>
<p>At 3,500 RPM the throttle opens from 10% to full at 3 seconds and returns at 6 seconds.
Listen for how strongly the engine pulls and whether it settles back to the same level.</p>
<p>Choose <b>Listening position</b> to compare the revised microphone presets. Press Space to play
and the number keys to switch. The plots, measurements and downloads use the listening gains.</p>
''' + player(groups) + '''
<h2>Unadjusted live output</h2>
<p>Stereo RMS in dBFS for the last second of each throttle setting, before listening gains or fades.
The change column shows full throttle minus the first light-load interval in dB.</p>
<section><table><thead><tr><th>Engine</th><th>Build</th><th>10%</th><th>Full</th><th>10% again</th><th>Change</th>
</tr></thead><tbody>''' + ''.join(rows) + '''</tbody></table></section>
<p>Both builds use the same light-quality WebAssembly dyno schedule and stock settings.
These are simulated outputs. The microphone positions approximate generic vehicle acoustics.</p></html>''')
