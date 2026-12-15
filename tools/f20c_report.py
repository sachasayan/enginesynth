"""Usage: python3 tools/f20c_report.py capture-folder path/to/2002-Honda-F20C.ogg"""
import json
import re
import subprocess
import sys
from pathlib import Path

import numpy as np
from scipy.io import wavfile
from scipy.signal import welch

from listening_report import player

root = Path(sys.argv[1])
rate = 48000
reference = np.frombuffer(subprocess.check_output([
    'ffmpeg', '-loglevel', 'error', '-i', sys.argv[2], '-ar', '48000', '-ac', '2',
    '-f', 'f32le', '-']), '<f4').reshape(-1, 2)
windows = {3330: (71, 73), 2850: (62, 63), 3900: (91, 92)}
bands = [(2000, 4000), (4000, 8000), (8000, 12000)]


def metrics(x):
    _, psd = welch(x.astype(float), rate, nperseg=rate, axis=0)
    return np.array([10*np.log10(psd[a:b].sum()/psd[30:12000].sum()) for a, b in bands])


def loudness(y):
    run = subprocess.run(['ffmpeg', '-hide_banner', '-f', 'f32le', '-ar', '48000', '-ac', '2',
                          '-i', '-', '-af', 'ebur128', '-f', 'null', '-'],
                         input=y.tobytes(), capture_output=True, check=True)
    return float(re.findall(r'I:\s+(-?[0-9.]+) LUFS', run.stderr.decode())[-1])


def clip(title, stem, signals, note):
    # Whole-take EBU R128 adjustment with headroom for transients.
    levels = {}
    for key, y in signals.items():
        ramp = np.linspace(0, 1, 480)[:, None]
        y[:480] *= ramp
        y[-480:] *= ramp[::-1]
        levels[key] = loudness(y)
    target = min(-23, *(levels[k] - 20*np.log10(abs(y).max()) - 2 for k, y in signals.items()))
    versions, gains = {}, []
    for key, y in signals.items():
        gain = target - levels[key]
        path = root / f'f20c-{stem}-{key.lower()}.wav'
        wavfile.write(path, rate, np.rint(y * 10**(gain/20) * 32767).astype('<i2'))
        versions[key] = path
        gains.append(f'{key} {gain:+.1f} dB')
    return dict(title=title, note=note + '  ·  ' + ' / '.join(gains), versions=versions,
                stat=['Target LUFS', f'{target:.1f}'], loop=True)


clips, refs, rows = [], [], []
for rpm, (start, end) in windows.items():
    recording = reference[start*rate:end*rate]
    ref = metrics(recording)
    refs.append(clip(f'≈ {rpm:,} RPM', f'ref-{start}', {'Recording': recording.copy()},
                     f'Tyler Riddle · {start}–{end} s · RPM estimated from the firing tone, load unknown.'))
    for throttle in ([10, 25, 50, 100] if rpm == 3330 else [10]):
        name = f'{rpm}-{throttle}'
        traces = [(root / f'{name}-{key}.json').read_text() for key in ['original', 'revised']]
        assert traces[0] == traces[1] and all(abs(r-rpm) < .01 for r in json.loads(traces[0]))
        signals = {v: np.fromfile(root / f'{name}-{v.lower()}.f32', '<f4').reshape(2*rate, 2)[-len(recording):]
                   for v in ['Original', 'Revised']}
        old, new = [metrics(y) for y in signals.values()]
        print(name, 'reference / original / revised', ref.round(1), old.round(1), new.round(1))
        cells = ''.join(f'<td>{x:.1f}</td>' for triplet in zip(ref, old, new) for x in triplet)
        rows.append(f'<tr><th>{rpm:,} · {throttle}%</th>{cells}</tr>')
        clips.append(clip(f'{rpm:,} RPM · {throttle}% throttle', name, signals,
                          f'Fixed speed · final {end-start} s of a 3.5 s run.'))
assert (root/'free-original.json').read_text() == (root/'free-revised.json').read_text()
clips.insert(0, clip('Free rev · idle to redline', 'free',
                     {v: np.fromfile(root/f'free-{v.lower()}.f32', '<f4').reshape(-1, 2)
                      for v in ['Original', 'Revised']},
                     'Listen to idle, the first blip at 0.8 s, full throttle at 3 s and lift at 4.5 s.'))
groups = [dict(title='F20C · Simulation', clips=clips), dict(title='F20C · Real recording', clips=refs)]
(root/'index.html').write_text('''<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>F20C · Mechanical noise</title>
<style>
body{max-width:1050px;margin:4vh auto;padding:0 14px 3rem;background:#f6f5ef;color:#123435;font:16px/1.55 system-ui}
h1,h2{line-height:1.1;letter-spacing:-.035em}h1{font-size:clamp(32px,5vw,54px);margin:.3em 0}
h2{margin-top:1.5em}small{font:bold 12px monospace;letter-spacing:.12em;color:#27665b}
p{max-width:82ch}table{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums;font-size:14px}
th,td{text-align:right;padding:.55em;white-space:nowrap}th:first-child{text-align:left}
td:nth-child(3n+1){background:#daeee4;font-weight:600}th[colspan]{text-align:center}
tr{border-bottom:1px solid #abc4bb}section{overflow:auto}a{color:#096059}
</style><small>ENGINESYNTH / HONDA S2000</small><h1>Inside the F20C engine bay</h1>
<p>Switch between the original and revised mechanical sound with keys 1 and 2.
The revision reduces continuous cam and chain noise by 15.9 dB and valve ticks by 9.9 dB.
Both takes follow the same RPM trace.</p>''' + player(groups) + '''
<p>Choose <b>F20C · Real recording</b> for separate microphone excerpts. Each take has one playback
gain based on integrated loudness and a 10 ms fade at each end. Plots and WAV downloads include those adjustments.</p>
<h2>Treble relative to the whole signal</h2>
<p>Each number is a band’s share of 30 Hz–12 kHz power in dB before playback adjustments.
More negative values mean less treble. The 3,330 RPM clip guided tuning. The other speeds check
whether the direction holds elsewhere in the same recording.</p>
<section><table><thead><tr><th>Engine bay</th><th colspan="3">2–4 kHz</th><th colspan="3">4–8 kHz</th>
<th colspan="3">8–12 kHz</th></tr><tr><th>RPM · throttle</th>''' +
    '<th>Mic</th><th>Original</th><th>Revised</th>'*3 +
    '</tr></thead><tbody>' + ''.join(rows) + '''</tbody></table></section>
<p>The mic values repeat across throttle settings because the recorded load is unknown. The real
car’s specification and microphone response may also differ. The simulator uses the Japanese launch preset.
The reference is useful for assessing tone. Absolute level and throttle calibration require controlled measurements.</p>
<p>Source audio by Tyler Riddle,
<a href="https://commons.wikimedia.org/wiki/File:2002-Honda-F20C.ogg">2002 Honda F20C</a>,
<a href="https://creativecommons.org/licenses/by/3.0/">CC BY 3.0</a>.
Engine-bay P735 microphone. Excerpts trimmed, level adjusted, faded and converted to PCM16.</p></html>''')
