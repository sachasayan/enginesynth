"""Offline LFA comparison. Run after tools/lfa_capture.mjs as in docs/listening.md."""
import json
import sys
from pathlib import Path

import numpy as np
from scipy.io import wavfile

from exhaust_study import loudness, table
from listening_report import player

root = Path(sys.argv[1])
rate = 48000
clips, rows, levels = [], [], []


def measure(y, rpm, start, end):
    # One 100 ms Hann window per 50 ms, centered on a measured RPM sample.
    hz = np.fft.rfftfreq(4800, 1/rate)
    low = (hz >= 80) & (hz < 1800)
    high = (hz >= 1800) & (hz < 3400)
    upper = lower = 0.
    for i in range(round(start*500), round(end*500), 25):
        window = y[i*96-2400:i*96+2400].mean(axis=1)
        power = abs(np.fft.rfft(window*np.hanning(len(window))))**2
        bank = rpm[i]/24
        mask = abs(hz-np.rint(hz/bank)*bank) < 32
        upper += power[mask & high].sum()
        lower += power[low].sum()
    return 10*np.log10(upper/lower)


cases = [
    ('', 'Sustained pull', 'The valve begins opening at 2.13 s. Listen through 7.1 s.'),
    ('-free', 'Free revs', 'Listen for the third rise at 2.94 s and lift at 3.27 s.'),
]
intake = '--intake' in sys.argv
if intake:
    cases = [
        ('', 'Balanced · sustained pull', 'Listen from 2 s through the high notes at 6–7 s.'),
        ('-cabin', 'Cabin · sustained pull', 'Listen for the middle of the pull around 4–5 s.'),
        cases[-1],
    ]
for suffix, title, note in cases:
    signals, lufs = {}, {}
    rpm = json.loads((root/f'base{suffix}.json').read_text())
    assert len(rpm) == 4000 and rpm == json.loads((root/f'revised{suffix}.json').read_text())
    for label, stem in [('Original', 'base'), ('Revised', 'revised')]:
        y = np.fromfile(root/f'{stem}{suffix}.f32', '<f4').reshape(8*rate, 2)
        assert np.isfinite(y).all()
        levels.append([title+' · '+label, 10*np.log10(np.mean(y*y)), 20*np.log10(abs(y).max())])
        if not suffix:
            rows.append([label, *(measure(y, rpm, a, b) for a, b in
                                  [(.35, 1.95), (2.15, 2.55), (2.55, 4.5), (4.5, 5.75), (5.75, 7.05)])])
        ramp = np.linspace(0, 1, 480)[:, None]
        y[:480] *= ramp
        y[-480:] *= ramp[::-1]
        signals[label] = y
        lufs[label] = loudness(y)
    target = min(-21, *(lufs[k]-20*np.log10(abs(y).max())-2 for k, y in signals.items()))
    versions, gains = {}, []
    for label, y in signals.items():
        gain = target-lufs[label]
        path = root/f'LFA{suffix}-{label}.wav'
        wavfile.write(path, rate, np.rint(y*10**(gain/20)*32767).astype('<i2'))
        gains.append(f'{label} {gain:+.1f} dB')
        versions[label] = path
    clips.append(dict(title=title, versions=versions, loop=True, stat=['Target LUFS', f'{target:.1f}'],
                      note=note+' · Playback gain · '+' / '.join(gains)))

html = '''<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Lexus LFA · Acceleration</title>
<style>
body{max-width:1040px;margin:4vh auto;padding:0 14px 4rem;background:#f6f5ef;color:#123435;font:16px/1.55 system-ui}
h1,h2{line-height:1.12;letter-spacing:-.035em}h1{font-size:clamp(32px,5vw,54px);margin:.3em 0}
h2{margin-top:1.6em}small{font:bold 12px monospace;letter-spacing:.12em;color:#27665b}
p{max-width:82ch}table{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums;font-size:14px}
th,td{text-align:right;padding:.65em;white-space:nowrap}th:first-child{text-align:left}
tbody tr:last-child{background:#daeee4}tr{border-bottom:1px solid #abc4bb}
section{overflow:auto}a{color:#14685d}
</style><small>ENGINESYNTH / LEXUS LFA / 1LR-GUE</small>
<h1>Smoothing the LFA’s rising note</h1>
<p>Press <b>1</b> for the previous bypass or <b>2</b> for the revision.
Start at 1.7 s and listen for the buzz that entered at <b>2.2 s</b>. Compare again above 6 s.
Choose <b>Free revs</b> to check shorter bursts.</p>'''
if intake:
    html = html.split('<h1>')[0] + '''<h1>Inside the LFA intake</h1>
<p>Press <b>1</b> for the individual throttle mouths or <b>2</b> for the resonant tank.
Choose <b>Cabin</b> to hear the additional sound duct. Both takes keep the corrected exhaust bypass.</p>'''
html += player([dict(title='Lexus LFA', clips=clips)])
html += '''<p>Both versions run in Light quality with the Balanced mix. Each pair uses identical throttle
commands and RPM traces. Loudness is matched by a single gain per take. Player measurements
and WAVs include that gain and 10 ms boundary fades.</p>
<h2>Listening reference</h2>
<p>Play <a href="https://www.asoundeffect.com/sound-library/lexus-lfa/">Pursuit Sound’s LFA preview</a>
from 4.5 to 11.6 s. The simulated pull follows the pitch of that passage at assumed full throttle.
The demo’s microphone mix and load are unknown. Its audio is separate from this report and the engine.</p>
<p><a href="https://media.lexus.co.uk/sounds-spectacular/">Lexus describes a bypass above 3,000 RPM</a>.
The earlier model added a separate pulse response at that point. The revision removes it and
gradually brightens the existing exhaust while the engine is under load. The filter and fade are listening estimates. The gas solver retains the same muffler geometry.</p>
<h2>Upper harmonics through the pull</h2>
<p>Before playback adjustment, we track energy within 32 Hz of bank harmonics in the
1.8–3.4 kHz range relative to 80 Hz–1.8 kHz. Values closer to zero mean stronger upper notes.
Times are seconds into the simulated pull.</p>'''
if intake:
    html = html.replace('in Light quality with the Balanced mix', 'in Light quality at the indicated position')
    start = html.index('<p><a href="https://media.lexus')
    html = html[:start] + '''<p><a href="https://archive.yamaha.com/en/news_release/2009/20091021.html">Yamaha</a>
describes a vibrating intake tank and a 500 Hz cabin duct.
<a href="https://media.lexus.co.uk/sounds-spectacular/">Lexus</a> describes how the intake note rises through
the rev range. The model uses fluctuations in the ten throttle flows. Its acoustic response is an estimate.
The individual throttles still draw ambient air in the gas solver.</p>
<h2>Upper harmonics · Balanced pull</h2>''' + html[html.index('<p>Before playback'):]
html += table(['dB', '0.35–1.95', '2.15–2.55', '2.55–4.50', '4.50–5.75', '5.75–7.05'], rows)
html += '<h2>Raw simulator levels</h2>'+table(['Take', 'RMS dBFS', 'Peak dBFS'], levels)
(root/'index.html').write_text(html+'</html>')
print(rows, levels)
