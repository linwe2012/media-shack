"""Offline macOS/Linux queue test. Pass a local copy of FFmpeg's 688 KiB
https://samples.ffmpeg.org/V-codecs/IV50/cat_attack.avi. No user library/DB.
Only generated files are fault-injected, never the sample passed to the test.
"""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def test(sample, root):
    if hashlib.sha256(sample.read_bytes()).hexdigest() != "2fd70388f86f19681f9d182c83d8f56c839fac5e788b0fe2a287bf55e57a0f7b":
        raise SystemExit("Expected the unmodified FFmpeg IV50 fixture")
    ffmpeg = Path(shutil.which("ffmpeg")).resolve()
    ffprobe = Path(shutil.which("ffprobe")).resolve()
    source = root / "input.avi"
    subprocess.run([ffmpeg, "-nostdin", "-n", "-v", "error", "-protocol_whitelist", "file,pipe",
                    "-stream_loop", "4", "-i", sample, "-f", "lavfi", "-i", "sine=frequency=330:sample_rate=22050:duration=29",
                    "-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy", "-c:a", "pcm_s16le", "-shortest", source], check=True)
    packets = subprocess.check_output([ffprobe, "-v", "error", "-select_streams", "v:0", "-show_entries",
                                       "packet=pos,size", "-of", "compact=p=0", source], text=True)
    frames = [dict(item.split("=", 1) for item in row.split("|")) for row in packets.splitlines()]
    assert len(frames) == 870
    for stem, end in [("runout", 870), ("slice", 91)]:
        data = bytearray(source.read_bytes())
        for frame in frames[62:end]:
            offset, size = int(frame["pos"]) + 26, int(frame["size"]) - 26
            assert offset > 0 and size > 0 and offset + size <= len(data)
            data[offset:offset + size] = bytes(size)
        (root / (stem + ".avi")).write_bytes(data)
    shutil.copyfile(source, root / "rewind.avi")
    # Inject an encoder that silently stops delivering pictures only on its
    # first linear pass. The second pass, all seeks, and all probes are real.
    tools = root / "tools"
    tools.mkdir()
    (tools / "ffprobe").symlink_to(ffprobe)
    shim = tools / "ffmpeg"
    shim.write_text(f"""#!/usr/bin/env python3
import os, sys
args = sys.argv[1:]
if '-progress' in args and '-filter_complex' not in args and any(x.endswith('/rewind.avi') for x in args):
    args[-1:-1] = ['-filter:v:0', 'trim=end=2.05']
os.execv({str(ffmpeg)!r}, [{str(ffmpeg)!r}] + args)
""")
    shim.chmod(0o700)
    subprocess.run(["cargo", "test", "--release", "--offline", "--locked", "-p", "media-shack-core", "--lib",
                    "indeo5_real_queue_entry", "--", "--ignored", "--nocapture"], check=True,
                   cwd=Path(__file__).resolve().parents[1], env=dict(os.environ, MEDIA_SHACK_INDEO_TEST_DIR=str(root)))
    for name in ["input.mkv", "rewind.mkv", "slice.mkv"]:
        def audio_hash(path):
            return subprocess.check_output([ffmpeg, "-v", "error", "-nostdin", "-i", path, "-map", "0:a:0",
                                            "-c", "copy", "-f", "hash", "-hash", "sha256", "-"])
        assert audio_hash(source) == audio_hash(root / name), "PCM bytes changed"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="ms-indeo5-") as d:
        test(Path(sys.argv[1]).resolve(), Path(d).resolve())
