"""Build the offline exhaust study from exhaust_trace captures. See docs/listening.md."""
import json
import re
import subprocess
import sys
from pathlib import Path

import numpy as np
from scipy.io import wavfile
from scipy.signal import resample_poly

from listening_report import player

ROOT = Path(sys.argv[1])
RATE = 48000
ENGINES = {
    'lexus_1lr_gue': 'Lexus LFA',
    'porsche_carrera_gt_v10': 'Carrera GT',
    'v8_cross': 'Crossplane V8',
    'honda_f20c': 'Honda F20C',
    'porsche_911_77_rs': 'Porsche 911 RS',
    'audi_sport_quattro_s1_e2': 'Audi Quattro',
    'yamaha_r1_crossplane': 'Yamaha R1',
    'dodge_hellcat_62': 'Dodge Hellcat',
}
GRID = {'Light': 'light', 'Finer outlet': 'mesh1000', 'Heavy': 'heavy'}
LINK = {'Stock': 'light', '15 mm': 'cross15', '30 mm': 'cross30'}


def trace(engine, variant, point='4800-1'):
    d = json.loads((ROOT/f'{engine}-{variant}-{point}/trace.json').read_text())
    x = np.array(d['phase'])
    freq = np.fft.rfftfreq(len(x), 1/d['rate'])
    power = abs(np.fft.rfft(x, axis=0))**2

    def band(lo, hi):
        return power[(freq >= lo) & (freq < hi)].sum(axis=0)

    with np.errstate(invalid='ignore'):
        balance = 10*np.log10(band(1200, 4000)/band(80, 1200))
        bank = 10*np.log10(power[5]/power[10])
    return dict(zip(d['stages'], balance)), dict(zip(d['stages'], bank)), d['torque']


def sweep(engine, variant):
    rate, y = wavfile.read(ROOT/f'{engine}-{variant}-sweep/sweep.wav')
    assert y.shape == (round(rate*4.4), 2) and rate % RATE == 0
    return resample_poly(y, 1, rate//RATE, axis=0)


def lift(engine, y):
    # Least-squares tracking of the nominal four-stroke firing tone in 50 ms windows.
    spec = json.loads((Path(__file__).resolve().parents[1]/'engines/defs'/f'{engine}.json').read_text())
    t = np.arange(len(y))/RATE
    ramp = np.clip((t-.36)/2.10, 0, 1) - np.clip((t-2.50)/1.80, 0, 1)
    rpm = 2300 + (min(.89*spec['redline'], 7600)-2300)*ramp
    phase = np.cumsum(rpm)*(2*np.pi*len(spec['firing'])/(120*RATE))
    basis = np.column_stack((np.sin(phase), np.cos(phase)))

    def measure(start, duration):
        total = fitted = 0.
        for i in range(round(start*RATE), round((start+duration)*RATE), RATE//20):
            sl = slice(i, i+RATE//20)
            x, a = y[sl].astype(float), basis[sl]
            total += np.sum(x*x)
            fitted += np.sum((a @ np.linalg.lstsq(a, x, rcond=None)[0])**2)
        return total/duration, 100*fitted/total

    up, pull = measure(.71, 1.4)
    down, coast = measure(2.80, 1.2)
    return pull, coast, 10*np.log10(down/up)


def loudness(y):
    result = subprocess.run(['ffmpeg', '-hide_banner', '-f', 'f32le', '-ar', str(RATE),
                             '-ac', '2', '-i', '-', '-af', 'ebur128', '-f', 'null', '-'],
                            input=y.astype('<f4').tobytes(), capture_output=True, check=True)
    return float(re.findall(r'I:\s+(-?[0-9.]+) LUFS', result.stderr.decode())[-1])


def clip(engine, title, variants):
    signals, levels = {}, {}
    for key in variants.values():
        y = sweep(engine, key)
        ramp = np.linspace(0, 1, 480)[:, None]
        y[:480] *= ramp
        y[-480:] *= ramp[::-1]
        signals[key] = y
        levels[key] = loudness(y)
    target = min(-23, *(levels[k]-20*np.log10(abs(y).max())-2 for k, y in signals.items()))
    versions, gains = {}, []
    for label, key in variants.items():
        gain = target-levels[key]
        path = ROOT/f'{engine}-{key}-{title.split()[0]}.wav'
        wavfile.write(path, RATE, np.rint(signals[key]*10**(gain/20)*32767).astype('<i2'))
        versions[label] = path
        gains.append(f'{label} {gain:+.1f} dB')
    return dict(title=title, versions=versions, note='Playback gain · '+' / '.join(gains),
                loop=True, stat=['Target LUFS', f'{target:.1f}'])


def table(headers, rows):
    head = ''.join(f'<th>{h}</th>' for h in headers)
    body = ''
    for name, *values in rows:
        cells = ''.join(f'<td>{v:.1f}</td>' if np.isfinite(v) else '<td>—</td>' for v in values)
        body += f'<tr><th>{name}</th>{cells}</tr>'
    return f'<section><table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></section>'


if __name__ == '__main__':
    groups, grid, stages, controls, release, banks = [], [], [], [], [], []
    headers = []
    for engine, name in ENGINES.items():
        clips = [clip(engine, 'Grid resolution', GRID)]
        if engine == 'lexus_1lr_gue':
            clips.append(clip(engine, 'Junction diameter', LINK))
            for label, key in LINK.items():
                bank = trace(engine, key)[1]
                banks.append([label, *(bank[k] for k in ('collector', 'secondary_end', 'merge', 'radiated', 'left'))])
        if engine in ('lexus_1lr_gue', 'porsche_carrera_gt_v10'):
            clips.append(clip(engine, 'Header path', {'Enabled': 'light', 'Bypassed': 'no_header'}))
            for key in ('light', 'no_header'):
                headers.append([name + (' · on' if key == 'light' else ' · off'),
                                *lift(engine, sweep(engine, key)), trace(engine, key)[1]['left']])
        groups.append(dict(title=name, clips=clips))
        data = {k: trace(engine, k)[0] for k in [*GRID.values(), 'final', 'straight', 'small_collector', 'all_k']}
        stages.append([name, *(data['light'][k] for k in ('valve', 'primary_end', 'collector',
                       'secondary_end', 'merge', 'before', 'after', 'radiated'))])
        grid.append([name, *(data[k]['radiated'] for k in [*GRID.values(), 'final'])])
        controls.append([name, *(data[k]['radiated']-data['light']['radiated']
                                 for k in ('straight', 'small_collector', 'all_k'))])
        release.append([name, *lift(engine, sweep(engine, 'light')),
                        *(lift(engine, sweep(engine, k))[1] for k in ('mesh1000', 'heavy'))])

    html = '''<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>EngineSynth · Exhaust study</title>
<style>
body{max-width:1040px;margin:4vh auto;padding:0 14px 4rem;background:#f6f5ef;color:#123435;font:16px/1.55 system-ui}
h1,h2{line-height:1.12;letter-spacing:-.035em}h1{font-size:clamp(32px,5vw,54px);margin:.3em 0}
h2{margin-top:1.6em}small{font:bold 12px monospace;letter-spacing:.12em;color:#27665b}
p{max-width:82ch}table{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums;font-size:14px}
th,td{text-align:right;padding:.65em;white-space:nowrap}th:first-child{text-align:left}
tbody tr:first-child{background:#daeee4;font-weight:600}tr{border-bottom:1px solid #abc4bb}
section{overflow:auto}summary{cursor:pointer;font-weight:650}details{margin-top:1.5em}
</style><small>ENGINESYNTH / 08 ENGINES / EXHAUST ONLY</small>
<h1>What survives the exhaust?</h1>
<p>Start with the Lexus LFA. Listen as the throttle shuts at <b>2.45 s</b>.
The descending whistle survives both grid changes. Choose <b>Junction diameter</b>
to hear how separating the banks fills out the lower note, especially early in the pull.</p>'''
    html += player(groups)
    html += '''<p>Light is the live 48 kHz solver. Finer outlet keeps that rate and decreases the target
outlet cell length from 35.5 to 23.7 mm. Heavy runs at 96 kHz. Each engine follows the same
commands across takes, from 2,300 RPM to 89% of redline capped at 7,600 RPM and back.
The forced descent makes sustained tones easy to hear. In free revs the engine sets its own pace.</p>
<p>The player uses 48 kHz stereo, 10 ms edge fades and one integrated loudness adjustment per take.
Plots, levels and downloads include playback gain. All tables below use signals before fades and gain.</p>
<h2>How much of the descent is one note?</h2>
<p>Each percentage is the share of exhaust energy that follows the nominal firing frequency.
The lift level is relative to the pull at the same RPM range. On the LFA the firing note dominates
even as the level falls. The Carrera GT sheds more of that note. Uneven firing can put most
energy at other frequencies, as on the R1. A low share alone says little about realism.</p>'''
    html += table(['Engine', 'Light pull %', 'Light lift %', 'Light Δ dB', 'Finer lift %', 'Heavy lift %'], release)
    html += '''<p>We fit a sine and cosine to the commanded firing phase in each 50 ms window,
then divide their combined fitted energy by total stereo energy. The pull spans 0.71–2.11 s
and the lift spans 2.80–4.00 s. Both cover the middle two thirds of the RPM range.</p>
<h2>Where a finer grid helps</h2>
<p>At 4,800 RPM and full throttle, compare the first tip’s upper harmonics (1.2–4 kHz)
with its lower band (80 Hz–1.2 kHz) in dB. More negative means less upper energy relative
to the lower band. Final is a 192 kHz offline calculation with different solver settings.
It provides a numerical comparison only. We have no matched microphone measurement here.</p>'''
    html += table(['First tip · dB', *GRID, 'Final'], grid)
    html += '''<h2>Why the LFA is different</h2>
<p>At this speed each bank fires at 200 Hz. Together the banks fire at 400 Hz.
The table tracks 200 Hz relative to 400 Hz, in dB. The 200 Hz component fades toward the
shared junction, but the separate header path brings it back in the audible left channel.
Splitting the junction into two equal volumes linked by an opening makes a much larger
difference at one tip than in the stereo output. The openings are experiments.</p>'''
    html += table(['LFA · dB', 'Collector', 'Secondary end', 'Junction A', 'First tip', 'Left output'], banks)
    html += '''<h2>Does the V10 header cause the whistle?</h2>
<p>Choose <b>Header path</b> for either V10. Bypassing the path removes both the pressure-driven
header sound and its load-dependent adjustment of the outlets. The firing tone still dominates
the LFA on lift, and the output loses only about 1 dB from pull to lift. With the path enabled
the drop is closer to 6 dB. The last column measures the two tones at fixed 4,800 RPM.</p>'''
    html += table(['Header path', 'Pull %', 'Lift %', 'Lift Δ dB', 'Left 200 / 400 Hz · dB'], headers)
    html += '''<details open><summary>Follow the pressure through the Light solver</summary>
<p>Upper to lower band ratio in dB, averaged in crank phase over 16 cycles after 0.75 s of warmup.
The first sensor sits just inside the primary pipe. Before and after are about 45 mm from the
muffler edges. Dashes mark absent stages. Local pressures include reflected waves, so subtracting
adjacent values does not measure transmission loss. The tip uses the time derivative of volume flow
at a nominal metre. Its frequency weighting differs from pressure inside the pipe.</p>'''
    html += table(['Stage · dB', 'Valve', 'Primary end', 'Collector', 'Secondary end', 'Merge',
                   'Before', 'After', 'First tip'], stages)
    html += '''</details><details open><summary>Change one model setting at a time</summary>
<p>Change in first-tip band ratio from Light, in dB. The straight section replaces the muffler
with tailpipe bore and friction 0.02. Halving collector volume also shrinks any shared merge.
Koren changes the reconstruction method along the exhaust. Geometry changes affect the engine
itself. For example, the straight section raises LFA torque from 410 to 446 N·m at this point.</p>'''
    html += table(['Change · dB', 'Straight section', 'Half volume', 'Koren'], controls)
    (ROOT/'index.html').write_text(html+'</details></html>')
