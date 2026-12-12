"""Render a project and compare against a WAV exported from the same timeline origin."""
import argparse
import math
from pathlib import Path
import struct
import subprocess
import tempfile
import time


def audio(stream):
    """Find a standard RIFF data chunk and return its format and frame count."""
    header = stream.read(12)
    if header[:4] != b"RIFF" or header[8:] != b"WAVE":
        raise ValueError(f"Expected RIFF WAVE in {stream.name}")
    fmt = None
    while chunk := stream.read(8):
        name, size = struct.unpack("<4sI", chunk)
        start = stream.tell()
        if name == b"fmt ":
            data = stream.read(min(size, 40))
            codec, channels, rate, _, stride, bits = struct.unpack_from("<HHIIHH", data)
            if codec == 65534:
                codec = struct.unpack_from("<I", data, 24)[0]
            if (codec, bits) not in ((1, 16), (1, 24), (1, 32), (3, 32), (3, 64)):
                raise ValueError(f"Unsupported WAV format {codec}/{bits}")
            if not rate or not channels or stride != channels * (bits // 8):
                raise ValueError("Invalid WAV sample layout")
            fmt = rate, channels, bits, codec
        elif name == b"data" and fmt:
            if not size or size % stride or start + size > Path(stream.name).stat().st_size:
                raise ValueError(f"Empty or truncated audio in {stream.name}")
            return fmt, size // stride
        stream.seek(start + size + (size & 1))
    raise ValueError(f"No WAV data in {stream.name}")


def read(stream, fmt, frames):
    _, channels, bits, codec = fmt
    data = stream.read(frames * channels * (bits // 8))
    if bits == 24:
        return (int.from_bytes(data[i:i+3], "little", signed=True) / 8388608
                for i in range(0, len(data), 3))
    code = {(1, 16): "h", (1, 32): "i", (3, 32): "f", (3, 64): "d"}[codec, bits]
    scale = 1 if codec == 3 else 2 ** (bits - 1)
    return (v / scale for v, in struct.iter_unpack("<" + code, data))


def db(amp):
    return 20 * math.log10(amp) if amp else -math.inf


def compare(output, reference, tail):
    with output.open("rb") as a, reference.open("rb") as b:
        actual, frames = audio(a)
        expected, count = audio(b)
        rate, channels = expected[:2]
        if actual[:2] != expected[:2]:
            raise ValueError("Sample rates and channel counts must match")
        if not 0 <= frames - count <= round(rate * tail):
            raise ValueError(f"Frame count mismatch ({frames} vs {count}), check render range and tail")
        print(f"{count} frames at {rate} Hz, {channels} channels, {frames-count} extra output frames excluded")
        power = [0.0, 0.0, 0.0]
        peak = 0.0
        for offset in range(0, count, 16384):
            n = min(16384, count - offset)
            for x, y in zip(read(a, actual, n), read(b, expected, n), strict=True):
                d = x - y
                if not math.isfinite(d):
                    raise ValueError(f"Nonfinite audio near frame {offset}")
                power[0] += x*x
                power[1] += y*y
                power[2] += d*d
                peak = max(peak, abs(d))
        if not power[0] or not power[1]:
            raise ValueError("Silent output or reference, check project media and plug-ins")
        x, y, residual = [db(math.sqrt(p / (count * channels))) for p in power]
        print(f"RMS dBFS  daw {x:.3f}  reference {y:.3f}  difference {residual:.3f}  peak difference {db(peak):.3f}")
        return residual


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", type=Path)
    parser.add_argument("reference", type=Path)
    parser.add_argument("--daw", type=Path, default=Path("target/fast/daw.exe"))
    parser.add_argument("--tail", type=float, default=0, help="Allowed extra output seconds (default 0)")
    parser.add_argument("--limit", type=float, help="Maximum RMS residual in dBFS")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="daw-project-") as folder:
        output = Path(folder) / "actual.wav"
        start = time.perf_counter()
        subprocess.run([args.daw.resolve(strict=True), "render", args.project.resolve(strict=True), output],
                       check=True, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        print(f"Render including startup and file I/O took {time.perf_counter()-start:.3f} s")
        residual = compare(output, args.reference, args.tail)
        if args.limit is not None and residual > args.limit:
            raise SystemExit("Residual exceeds limit")
