"""Exercise the public video CLI using locally generated, color-coded fixtures.

Run with Python 3, ffmpeg (including libx264 and libwebp), ffprobe and DOGUBAKO_BIN set to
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
    clip("ntsc.mp4", "color=red:s=160x96:r=30000/1001,"
         "drawbox=c=lime:t=fill:enable='eq(n,100)'", "-frames:v", "101")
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
    ffmpeg("-i", root / "long-audio.mp4", "-c", "copy", root / "tail.mkv")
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
            ("ntsc", "100%", "G", 100 * 1001 / 30000, False),
            ("vfr", "0.4", "B", 0.7, False),
            ("vfr", "100%", "G", 2.9, False),
        ]:
            with self.subTest(clip=clip, at=at):
                result, (out,) = self.run_tool("thumbnail", clip + ".mp4", "--mode",
                                               "time", "--time", at, "--format", "png")
                self.assertEqual(colors(out), expected)
                self.assertAlmostEqual(result["data"]["files"][0]["time"], seconds, places=5)
                self.assertEqual(bool(result["warnings"]), warn)

    def test_missing_frame_formats(self):
        # With no frame left, some encoders exit successfully with an empty
        # file, while others fail. Neither is a usable image.
        for mode in ("time", "best"):
            for fmt in ("jpg", "png", "webp"):
                with self.subTest(mode=mode, fmt=fmt):
                    result, (out,) = self.run_tool("thumbnail", "ending.mp4", "--mode", mode,
                                                   "--time", "99.99%", "--format", fmt)
                    self.assertEqual(colors(out), "G")
                    self.assertIn("00:00:09.967", " ".join(result["warnings"]))

    def test_representative(self):
        for at in ("10%", "100%"):
            result, (out,) = self.run_tool("thumbnail", "ending.mp4", "--mode", "best",
                                           "--time", at)
            self.assertEqual(colors(out), "R")
            self.assertEqual(result["data"]["files"][0]["time"], 1)
            self.assertEqual(bool(result["warnings"]), at == "100%")

    def test_preview(self):
        for name, length, width, starts, frames in [
            ("halves", "2", "0", [0.25, 2.75], "R" * 60 + "B" * 60),
            ("halves", "2", "121", [0.25, 2.75], "R" * 60 + "B" * 60),
            ("long-audio", "1", "0", [0], "R" * 30 + "B" * 30),
            ("vfr", "0.5", "0", [0.5, 2], "R" * 6 + "B" * 24),
            ("short", "1", "0", [0], "G"),
        ]:
            with self.subTest(name=name, width=width):
                result, (out,) = self.run_tool("preview", name + ".mp4", "--segments", "2",
                                               "--segment-seconds", length, "--width", width)
                streams = probe(out)["streams"]
                self.assertEqual(streams[0]["codec_type"], "video")
                self.assertEqual(colors(out), frames)
                self.assertEqual(result["data"]["files"][0]["segments"], starts)
                self.assertEqual(len(streams), 2 if name == "long-audio" else 1)
                for stream in streams:
                    self.assertAlmostEqual(float(stream["duration"]), len(frames) / 30, places=4)
                if width == "121":
                    self.assertEqual(streams[0]["width"], 122)
                    self.assertIn("122", " ".join(result["warnings"]))

    def test_matroska_preview(self):
        result, (out,) = self.run_tool("preview", "tail.mkv", "--segments", "2",
                                       "--segment-seconds", "1", "--width", "0")
        self.assertEqual(colors(out), "R" * 30 + "B" * 30)
        self.assertIn("audio", " ".join(result["warnings"]))

    def test_variable_rate(self):
        for tool, args in [("convert", []), ("trim", ["--duration", "3"])]:
            with self.subTest(tool=tool):
                _, (out,) = self.run_tool(tool, "vfr.mp4", *args)
                self.assertEqual(colors(out), "RRBG")
                times = subprocess.check_output([
                    "ffprobe", "-v", "error", "-of", "json", "-select_streams", "V:0",
                    "-show_frames", "-show_entries", "frame=best_effort_timestamp_time", out,
                ])
                self.assertEqual([float(f["best_effort_timestamp_time"])
                                  for f in json.loads(times)["frames"]], [0, .2, .7, 2.9])
                self.assertAlmostEqual(float(probe(out)["format"]["duration"]), 3, places=4)

    def test_trim(self):
        _, (out,) = self.run_tool("trim", "halves.mp4", "--start", "2", "--end", "3")
        self.assertEqual(colors(out), "R" * 15 + "B" * 15)
        for name, start in [("long-audio.mp4", "3"), ("vfr.mp4", "1")]:
            with self.subTest(name=name):
                result, files = self.run_tool("trim", name, "--start", start,
                                              "--duration", "1", status=2)
                self.assertFalse(files)
                self.assertEqual(result["error"]["code"], "invalid_input")

    def test_extract(self):
        result, files = self.run_tool("extract-frames", "vfr.mp4", "--mode", "timestamps",
                                      "--timestamps", "0,0.4,2.9,3,0.4")
        self.assertEqual([colors(f) for f in files], ["R", "B", "G", "B"])
        self.assertEqual(len(set(files)), 4)
        self.assertEqual([round(f["time"], 6) for f in result["data"]["frames"]],
                         [0, .7, 2.9, .7])
        self.assertIn("00:00:03", " ".join(result["warnings"]))

    def test_out_of_range(self):
        for tool, args, param in [
            ("thumbnail", ["--mode", "time", "--time", "101%"], "time"),
            ("trim", ["--start", "3"], "start"),
            ("extract-frames", ["--mode", "timestamps", "--timestamps", "3,11"], "timestamps"),
        ]:
            with self.subTest(tool=tool):
                result, files = self.run_tool(tool, "vfr.mp4", *args, status=2)
                self.assertFalse(files)
                self.assertEqual(result["error"]["param"], param)
                self.assertEqual(result["error"]["code"], "invalid_input")

    def test_rotation(self):
        for tool, args in [("convert", []), ("convert", ["--video-codec", "copy"]),
                           ("trim", ["--duration", "1"]), ("preview", ["--width", "0"])]:
            with self.subTest(tool=tool, args=args):
                result, (out,) = self.run_tool(tool, "rotated.mp4", *args)
                info = probe(out)
                if tool == "convert":
                    self.assertEqual(info["format"]["tags"]["title"], "Two halves")
                v = info["streams"][0]
                expected = (161, 97) if "copy" in args else (98, 162)
                self.assertEqual((v["width"], v["height"]), expected)
                self.assertEqual(bool(result["warnings"]), "copy" not in args)
                # The blue half should be on top after applying the display matrix once.
                pixels = ffmpeg("-i", out, "-vf", "format=rgb24,scale=1:2:flags=neighbor",
                                "-frames:v", "1", "-f", "rawvideo", "-")
                self.assertGreater(pixels[2], 200)
                self.assertGreater(pixels[3], 200)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--fixtures":
        fixtures(Path(sys.argv[2]))
    else:
        unittest.main()
