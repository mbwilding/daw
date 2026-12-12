"""Compare every pair of repeated WAV exports from one host, without realigning."""
import argparse
from contextlib import ExitStack
from itertools import combinations
import math
from pathlib import Path
from statistics import median

from compare_project import audio, db, read


def compare_repeats(paths):
    if len(set(path.resolve() for path in paths)) != len(paths) or len(paths) < 2:
        raise ValueError("Provide at least two distinct renders")
    with ExitStack() as stack:
        streams = [stack.enter_context(path.open("rb")) for path in paths]
        headers = [audio(s) for s in streams]
        fmt, frames = headers[0]
        rate, channels = fmt[:2]
        if any(other[:2] != fmt[:2] or n != frames for other, n in headers):
            raise ValueError("Render rates, channels and lengths must match")
        pairs = list(combinations(range(len(paths)), 2))
        power = [0.0] * len(pairs)
        audible = [False] * len(paths)
        last = -1
        print(f"{len(paths)} renders, {len(pairs)} pairs, {frames} frames at {rate} Hz")
        for start in range(0, frames, rate):
            end = min(start + rate, frames)
            window = [0.0] * len(pairs)
            for pos in range(start, end, 16384):
                count = min(end - pos, 16384)
                blocks = []
                for i, (stream, (encoding, _)) in enumerate(zip(streams, headers)):
                    block = list(read(stream, encoding, count))
                    if len(block) != channels * count or not all(map(math.isfinite, block)):
                        raise ValueError(f"Invalid audio near frame {pos} in {paths[i]}")
                    audible[i] |= any(block)
                    blocks.append(block)
                for k, (a, b) in enumerate(pairs):
                    if blocks[a] == blocks[b]:
                        continue
                    diff = [x - y for x, y in zip(blocks[a], blocks[b])]
                    window[k] += sum(x * x for x in diff)
                    back = next(j for j, v in enumerate(reversed(diff)) if v)
                    last = max(last, pos + count - 1 - back // channels)
            power = [p + w for p, w in zip(power, window)]
            level = median(db(math.sqrt(w / ((end - start) * channels))) for w in window)
            print(f"Frames [{start}, {end})  median {level:.3f} dBFS RMS")
        if not all(audible):
            raise ValueError(f"Silent render in {paths[audible.index(False)]}")
        levels = [db(math.sqrt(p / (frames * channels))) for p in power]
        print(f"Full render dBFS RMS  min {min(levels):.3f}  median {median(levels):.3f}  max {max(levels):.3f}")
        print(f"Sample-identical pairs {power.count(0.0)}/{len(pairs)}")
        if last >= 0:
            print(f"Last differing frame {last} ({last / rate:.6f} s)")
        return levels


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("renders", type=Path, nargs="+")
    args = parser.parse_args()
    compare_repeats(args.renders)
