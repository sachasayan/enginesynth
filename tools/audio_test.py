"""Short regression renders against the installed CLI. Run after cargo build --release."""
import json
import math
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
BINARY = (Path(sys.argv.pop(1)).resolve() if len(sys.argv) > 1 and not sys.argv[1].startswith('-')
          else ROOT / 'sim/target.nosync/release/engsim')
BASE = dict(engine='i4', mode='dyno', duration=.1, warmup=.12, quality='live96+W',
            throttle=[[0, 1]], rpm=[[0, 8000]])


class RenderTest(unittest.TestCase):
    def render(self, invalid=False, **options):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        out = Path(tmp.name)
        scene = out / 'scene.json'
        scene.write_text(json.dumps({**BASE, **options}))
        result = subprocess.run([BINARY, 'render', scene, out], cwd=ROOT, capture_output=True, text=True)
        if invalid:
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertFalse((out / 'mix.wav').exists())
            return
        self.assertEqual(result.returncode, 0, result.stderr)
        return out

    def wav(self, out, name='mix'):
        # engsim writes 44-byte little-endian headers and interleaved samples.
        data = (out / (name + '.wav')).read_bytes()
        fmt, channels, rate = struct.unpack_from('<HHI', data, 20)
        self.assertEqual(rate, 48000)
        self.assertEqual(struct.unpack_from('<I', data, 40)[0], len(data) - 44)
        code = 'h' if fmt == 1 else 'f'
        frames = list(struct.iter_unpack('<' + code * channels, data[44:]))
        self.assertTrue(all(math.isfinite(x) for f in frames for x in f))
        return frames

    def test_warmup_reaches_filter(self):
        a = self.render()
        b = self.render(warmup=.08, duration=.14)
        for stem in ['stem_exhaust', 'stem_intake', 'stem_block']:
            self.assertEqual(self.wav(a, stem), self.wav(b, stem)[1920:], stem)

    def test_mix_edges(self):
        for quality in ['live48+W', 'live96+W', 'final']:
            with self.subTest(quality=quality):
                mix = self.wav(self.render(quality=quality))
                self.assertEqual(len(mix), 4800)
                self.assertEqual(mix[0], (0, 0))
                self.assertEqual(mix[-1], (0, 0))
                self.assertGreater(max(abs(l) for l, _ in mix), 5000)
                self.assertLess(max(abs(a[0] - b[0]) for a, b in zip(mix[:64], mix[1:])), 1000)

    def test_duration_rounds_once_at_output_rate(self):
        self.assertEqual(len(self.wav(self.render(duration=.010017, warmup=.00101))), 481)

    def test_torque_rows_include_first_and_last_windows(self):
        out = self.render(duration=.041)
        rows = [line.split(',') for line in (out / 'log.csv').read_text().splitlines()[1:]]
        self.assertEqual([float(r[0]) for r in rows], [0, .02, .04])
        self.assertGreater(float(rows[0][2]), 10)

    def test_strobe_preserves_audio_and_samples_the_right_cycle(self):
        for engine, cycle in [('twostroke_250', 360), ('i4', 720), ('wankel2', 1080)]:
            with self.subTest(engine=engine):
                cfg = dict(engine=engine, duration=.16, warmup=.05, rpm=[[0, 4800]], tele_rate=50,
                           tele_t0=.06, tele_t1=.158, strobe_deg=[11, 11])
                strobe = self.render(**cfg, tele_mode='strobe')
                realtime = self.render(**cfg, tele_mode='realtime')
                self.assertEqual(self.wav(strobe), self.wav(realtime))
                header = json.loads((strobe / 'telemetry.json').read_text())
                self.assertEqual(header['cycle_deg'], cycle)
                self.assertEqual(header['frames'], 5)
                fmt = '<' + str(header['frame_floats']) + 'f'
                data = (strobe / 'telemetry.bin').read_bytes()
                self.assertEqual(len(data), struct.calcsize(fmt) * header['frames'])
                for i, frame in enumerate(struct.iter_unpack(fmt, data)):
                    self.assertTrue(all(math.isfinite(x) for x in frame))
                    self.assertAlmostEqual(frame[0], .06 + i / 50, delta=2 / header['inner_rate'])
                    # A crossing is sampled within one inner step of its target angle.
                    error = math.remainder(math.degrees(frame[1]) - (i + 1) * 11, cycle)
                    self.assertLess(abs(error), .31)

    def test_throttle_reopens_without_shift_impulse(self):
        drive = dict(mass=1200, wheel_r=.31, final_drive=4, gears=[3.3, 2.1],
                     shift_rpm=4900, shift_time=.1)
        out = self.render(engine='i4_crossplane', mode='drive', start_rpm=5000, drive=drive,
                          duration=.2, warmup=.08, throttle=[[0, .6]], quality='live48+W')
        intake = self.wav(out, 'stem_intake')
        # Shift starts on the first step. Inspect the whole reopening, including filter delay.
        self.assertLess(max(abs(a[0] - b[0]) for a, b in zip(intake[4300:5000], intake[4301:])), 20)

    def test_ls9_exhaust_residual(self):
        # 4,800 rpm at 48 kHz gives exactly 1,200 frames per four-stroke cycle.
        # Compare ten aligned cycles: allow realistic cyclostationary exhaust rasp
        # and turbulent phase jitter while catching runaway noise or pure periodicity.
        for quality in ['live48+W+m+r', 'live96+W+m+r', 'final']:
            with self.subTest(quality=quality):
                out = self.render(engine='gm_ls9', duration=.25, warmup=.45, rpm=[[0, 4800]],
                                  throttle=[[0, .92]], quality=quality)
                data = self.wav(out, 'stem_exhaust')
                self.assertEqual(len(data), 12000)
                for channel in range(2):
                    x = [f[channel] for f in data]
                    cycle = [sum(x[i::1200]) / 10 for i in range(1200)]
                    tone = 10 * sum(s * s for s in cycle)
                    rest = sum((s - cycle[i % 1200]) ** 2 for i, s in enumerate(x))
                    self.assertGreater(tone, 0)
                    self.assertTrue(0.002 < rest / tone < 0.35, rest / tone)

    def test_invalid_render(self):
        for options in [dict(duration=0), dict(tele_rate=0), dict(mode='drive'), dict(quality='m72c0.8'),
                        dict(overrides={'rod': .001}), dict(overrides={'cr': 1}), dict(mode='dyon'),
                        dict(quality='finall'), dict(quality='m96c0'), dict(overrides={'typo': 0})]:
            with self.subTest(**options):
                self.render(invalid=True, **options)


if __name__ == '__main__':
    unittest.main()
