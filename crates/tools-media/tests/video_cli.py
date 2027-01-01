"""Exercise the public video CLI using locally generated, color-coded fixtures.

Run with Python 3, ffmpeg (including libx264), ffprobe and DOGUBAKO_BIN set to
the compiled CLI. Use --fixtures DIR to generate inputs for a browser run.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


def ffmpeg(*args):
    return subprocess.check_output(["ffmpeg", "-nostdin", "-v", "error", *args])


def probe(path):
    return json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json", path,
    ]))


def colors(path):
    """Decode every frame, with no implicit CFR duplication, to one RGB triplet."""
    raw = ffmpeg("-i", path, "-map", "0:V:0", "-vf", "scale=1:1,format=rgb24",
                 "-fps_mode", "passthrough", "-f", "rawvideo", "-")
    result = []
    for r, g, b in zip(raw[::3], raw[1::3], raw[2::3]):
        rgb = (r, g, b)
        if max(rgb) < 200 or sorted(rgb)[1] > 50:
            raise AssertionError(f"unexpected RGB {rgb} at frame {len(result)}")
        result.append("RGB"[rgb.index(max(rgb))])
    return "".join(result)


def fixtures(root):
    root.mkdir(parents=True, exist_ok=True)

    def clip(name, filters, *extra):
        ffmpeg("-f", "lavfi", "-i", filters, *extra, "-c:v", "libx264",
               "-preset", "ultrafast", "-fps_mode", "vfr", root / name)

    clip("ending.mp4", "color=red:s=160x96:r=30:d=10,"
         "drawbox=c=blue:t=fill:enable='gte(n,150)',"
         "drawbox=c=lime:t=fill:enable='eq(n,299)'")
    clip("short.mp4", "color=lime:s=160x96:r=30:d=0.03")
    # Only four frames, at 0, .2, .7 and 2.9 s.
    clip("vfr.mp4", "color=red:s=160x96:r=10:d=3,"
         "drawbox=c=blue:t=fill:enable='gte(n,7)',"
         "drawbox=c=lime:t=fill:enable='eq(n,29)',"
         "select='eq(n,0)+eq(n,2)+eq(n,7)+eq(n,29)'")
    clip("halves.mp4", "color=red:s=160x96:r=30:d=5,"
         "drawbox=c=blue:t=fill:enable='gte(n,75)'")
    clip("long-audio.mp4", "color=red:s=160x96:r=30:d=2,"
         "drawbox=c=blue:t=fill:enable='gte(n,30)'",
         "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo:d=10", "-c:a", "aac")
    clip("odd.mp4", "color=red:s=161x97:r=10:d=1,format=yuv444p,"
         "drawbox=x=80:w=81:h=ih:c=blue:t=fill", "-metadata", "title=Two halves")
    ffmpeg("-display_rotation", "90", "-i", root / "odd.mp4", "-c", "copy",
           root / "rotated.mp4")


class VideoCli(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        cls.binary = Path(os.environ["DOGUBAKO_BIN"]).resolve()
        fixtures(cls.root)

    def run_tool(self, tool, name, *args, status=0):
        run = subprocess.run(
            [self.binary, "video", tool, self.root / name, *args, "--json"],
            cwd=self.root, capture_output=True, text=True,
            env=dict(os.environ, DOGUBAKO_HOME=str(self.root / "home")),
        )
        self.assertEqual(run.returncode, status, run.stderr + run.stdout)
        result = json.loads(run.stdout)
        self.assertEqual(result["ok"], status == 0, result)
        files = [self.root / a["path"] for a in result.get("artifacts", [])]
        return result, files

    def test_thumbnail(self):
        self.assertEqual(colors(self.root / "ending.mp4"), "R" * 150 + "B" * 149 + "G")
        self.assertEqual(colors(self.root / "vfr.mp4"), "RRBG")
        for clip, at, expected, seconds, warn in [
            ("ending", "10%", "R", 1, False),
            ("ending", "99%", "B", 9.9, False),
            ("ending", "99.99%", "G", 299 / 30, True),
            ("ending", "100%", "G", 299 / 30, False),
            ("ending", "00:00:10", "G", 299 / 30, True),
            ("ending", "00:00:11", "G", 299 / 30, True),
            ("short", "100%", "G", 0, False),
            ("vfr", "100%", "G", 2.9, False),
        ]:
            with self.subTest(clip=clip, at=at):
                result, (out,) = self.run_tool("thumbnail", clip + ".mp4", "--mode",
                                               "time", "--time", at, "--format", "png")
                self.assertEqual(colors(out), expected)
                self.assertAlmostEqual(result["data"]["files"][0]["time"], seconds, places=5)
                self.assertEqual(bool(result["warnings"]), warn)

    def test_representative(self):
        for at in ("10%", "100%"):
            result, (out,) = self.run_tool("thumbnail", "ending.mp4", "--mode", "best",
                                           "--time", at)
            self.assertEqual(colors(out), "R")
            self.assertEqual(result["data"]["files"][0]["time"], 1)
            self.assertEqual(bool(result["warnings"]), at == "100%")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--fixtures":
        fixtures(Path(sys.argv[2]))
    else:
        unittest.main()
