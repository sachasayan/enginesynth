"""Embed a self-contained comparison player in an HTML report (NumPy and SciPy).

    from listening_report import player
    html = player([dict(title="LS9", clips=[
        dict(title="Full pull", note="Listen for the first upshift.",
             versions={"Original": "a.wav", "Revised": "b.wav"})
    ])])

Set group id to support data-cue links. Optional clip fields include loop,
fit (zoom quiet waveforms across all versions), and stat (label, value).
Use ordered version names. For comparisons beginning with Original, the
last version is initially audible. Other groups start on the first take.
Inputs are time-aligned 48 kHz mono or stereo PCM16 WAVs, at playback gain.
"""
import base64
import io
import json
from pathlib import Path
import wave

import numpy as np
from scipy.signal import resample_poly


def _encode(data):
    return base64.b64encode(data).decode('ascii')


def _plots(y):
    # Fixed 0..1 waveform and -83..-8 dB spectrogram scales across all takes.
    amplitude = abs(y).max(axis=1)
    bins = np.linspace(0, len(y), 680, endpoint=False, dtype=int)
    peaks = np.rint(255 * np.maximum.reduceat(amplitude, bins)).astype('u1')
    n = 2048
    frequencies = np.fft.rfftfreq(n, 1 / 48000)
    centers = np.linspace(0, len(y) - 1, 580, dtype=int)
    win = np.hanning(n)
    frames = np.pad(y, ((n // 2, n // 2), (0, 0)))[centers[:, None] + np.arange(n)]
    power = (abs(np.fft.rfft(frames * win[None, :, None], axis=1) * 2 / win.sum()) ** 2).mean(axis=2)
    edges = np.geomspace(45, 18000, 109)
    energy = []
    for a, b in zip(edges[:-1], edges[1:]):
        indices = (frequencies >= a) & (frequencies < b)
        if indices.any():
            energy.append(power[:, indices].max(axis=1))
        else:
            center = (a * b) ** .5 * n / 48000
            i = int(center)
            energy.append((1 + i - center) * power[:, i] + (center - i) * power[:, i + 1])
    db = 10 * np.log10(np.array(energy)[::-1] + 1e-14)
    pixels = ((np.clip(db, -83, -8) + 83) * 3.4).round().astype('u1')
    return _encode(peaks), _encode(pixels)


def _take(label, path):
    with wave.open(str(path), 'rb') as f:
        channels, width, rate, frames = f.getparams()[:4]
        if channels not in (1, 2) or width != 2 or rate != 48000 or not frames:
            raise ValueError(f'Expected mono/stereo 48 kHz PCM16 WAV at {path}')
        pcm = f.readframes(frames)
    y = np.frombuffer(pcm, '<i2').reshape(frames, channels) / 32768.
    # Canonical 44-byte header for lossless export and synchronous decoding.
    wav = io.BytesIO()
    with wave.open(wav, 'wb') as out:
        out.setparams((channels, 2, rate, frames, 'NONE', ''))
        out.writeframes(pcm)
    envelope, spec = _plots(y)
    true_peak = abs(resample_poly(y, 4, 1, axis=0, window=('kaiser', 9))).max()
    levels = [abs(y).max(), true_peak, np.sqrt(np.mean(y ** 2))]
    db = [round(float(20 * np.log10(x)), 3) if x else None for x in levels]
    return dict(label=label, file=Path(path).name, wav=_encode(wav.getvalue()),
                channels=channels, frames=frames, wave=envelope, spec=spec, db=db)


def player(groups):
    """Return a standalone player fragment. Include once per report."""
    result = []
    for group in groups:
        clips = []
        for clip in group['clips']:
            takes = [_take(*pair) for pair in clip['versions'].items()]
            if len({(t['frames'], t['channels']) for t in takes}) != 1:
                raise ValueError(f"Align duration and channels for {clip['title']}")
            clips.append(dict(clip, versions=takes))
        if not clips:
            raise ValueError('Each engine needs at least one clip')
        result.append(dict(group, clips=clips))
    if not result:
        raise ValueError('No engines to compare')
    data = json.dumps(result, separators=(',', ':')).replace('<', r'\u003c')
    return Path(__file__).with_name('player.html').read_text().replace('@@GROUPS@@', data)
