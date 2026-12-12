"""Compare synthetic automation, routing and cancellation with isolated REAPER float renders on Windows."""
import argparse
import array
import math
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import wave


RATE = 48000
CASES = [
    # name, shape, tension, fader, maximum RMS residual in dBFS
    ("linear", 0, 0, 0, -150),
    ("fader", 0, 0, 1, -150),
    ("step", 1, 0, 0, -150),
    ("slow", 2, 0, 0, -140),
    ("fast_start", 3, 0, 0, -140),
    ("fast_end", 4, 0, 0, -140),
    ("bezier", 5, 0, 0, -135),
    ("positive", 5, 0.6, 0, -130),
    ("negative", 5, -0.6, 0, -130),
]


def project(folder, name, shape, tension, fader):
    return f"""<REAPER_PROJECT 0.1 "7.86/win64" 0
SAMPLERATE {RATE} 1 0
RENDER_FILE "{folder}"
RENDER_PATTERN "{name}"
RENDER_FMT 0 2 {RATE}
RENDER_RANGE 1 0 4 0 1000
<RENDER_CFG
ZXZhdyAAAA==
>
<TRACK
VOLPAN 0.25 0 -1 -1 1
MAINSEND 1 0
<VOLENV2
ACT 1 -1
VOLTYPE {fader}
PT 0 0.5 {shape} 0 0 0 {tension}
PT 1 1 {shape} 0 0 0 {tension}
PT 2 0.5 0
>
<ITEM
POSITION 0
LENGTH 4
LOOP 0
FADEIN 1 0 0 1 0 0 0
FADEOUT 1 0 0 1 0 0 0
<SOURCE WAVE
FILE "dc.wav"
>
>
>
>
"""


def samples(path):
    data = path.read_bytes()
    pos = 12
    valid = False
    while pos + 8 <= len(data):
        kind, size = struct.unpack_from("<4sI", data, pos)
        pos += 8
        if kind == b"fmt ":
            fmt, channels, rate, _, _, bits = struct.unpack_from("<HHIIHH", data, pos)
            if fmt == 65534:
                fmt = struct.unpack_from("<H", data, pos + 24)[0]
            valid = (fmt, channels, rate, bits) == (3, 2, RATE, 32)
        if kind == b"data" and valid and size >= RATE * 4 * 8:
            result = array.array("f", data[pos:pos + RATE * 4 * 8])
            if len(result) == RATE * 4 * 2 and all(map(math.isfinite, result)):
                return result
        pos += size + size % 2
    raise ValueError(f"Expected four seconds of stereo float audio in {path}")


def cancellation(folder):
    """A signal below f32 resolution at 0.5 must survive a cancelling pair."""
    header = project(folder, "cancellation", 0, 0, 0).split("<TRACK", 1)[0]
    tracks = []
    for name, level in (("positive", 0.5), ("quiet", 2 ** -27), ("negative", -0.5)):
        data = struct.pack("<ff", level, level) * (4 * RATE)
        wav = struct.pack("<4sI4s4sIHHIIHH4sI", b"RIFF", 36 + len(data), b"WAVE", b"fmt ", 16,
                          3, 2, RATE, RATE * 8, 8, 32, b"data", len(data))
        (folder / f"source-{name}.wav").write_bytes(wav + data)
        tracks.append(f"""<TRACK
VOLPAN 1 0 -1 -1 1
MAINSEND 1 0
<ITEM
POSITION 0
LENGTH 4
LOOP 0
FADEIN 1 0 0 1 0 0 0
FADEOUT 1 0 0 1 0 0 0
<SOURCE WAVE
FILE "source-{name}.wav"
>
>
>
""")
    return header + "".join(tracks) + ">\n"


def pan_projects(folder):
    # Alternating left-only and right-only input exposes crossfeed in both directions.
    with wave.open(str(folder / "channels.wav"), "wb") as audio:
        audio.setparams((2, 2, RATE, 0, "NONE", "NONE"))
        audio.writeframes((struct.pack("<hh", 8192, 0) * RATE + struct.pack("<hh", 0, 8192) * RATE) * 2)
    cases = [
        ("balance", 3, ""),
        ("legacy", 0, ""),
        ("stereo", 5, ""),
        ("dual", 6, ""),
        ("pan_trim", 3, "<PANENV2\nACT 1 -1\nPT 0 0.25 0\n>"),
        ("width_trim", 5, "<WIDTHENV2\nACT 1 -1\nPT 0 0.5 0\n>"),
        ("pan_curve", 3, "<PANENV2\nACT 1 -1\nPT 0 0.75 2\nPT 2 -0.5 3\nPT 4 0.75 0\n>"),
        ("mute", 3, "<MUTEENV\nACT 1 -1\nPT 0 1 1\nPT 1.25075 0 1\nPT 1.2515 1 1\n>"),
    ]
    for name, mode, envelope in cases:
        header, media = project(folder, name, 0, 0, 0).split("<TRACK", 1)
        item = media[media.index("<ITEM"):].replace("dc.wav", "channels.wav")
        yield name, header + f"""PANLAW 1
PANMODE 3
PANLAWFLAGS 3
<TRACK
PANMODE {mode}
PANLAWFLAGS 3
WIDTH 0.4
VOLPAN 1 0.25 -1 -0.7 0.3
MAINSEND 1 0
{envelope}
{item}""", -135 if name == "pan_curve" else -145


    # Pre-FX gain should also reach a pre-FX send with the source main send disabled.
    for name, mode, env, value in [
        ("pre_volume", 3, "VOLENV", 0.5),
        ("pre_pan", 3, "PANENV", 0.5),
        ("pre_pan_stereo", 5, "PANENV", 0.5),
        ("pre_width", 5, "WIDTHENV", 0),
        ("pre_send", 3, "VOLENV", 0.5),
    ]:
        header, media = project(folder, name, 0, 0, 0).split("<TRACK", 1)
        item = media[media.index("<ITEM"):].replace("dc.wav", "channels.wav")
        send = name == "pre_send"
        if send:
            item = item.rsplit(">", 1)[0] + "<TRACK\nAUXRECV 0 1 1 0 0 0 0 0 0 -1:U 0 -1 ''\n>\n>\n"
        yield name, header + f"""PANLAW 1
PANLAWFLAGS 3
PANMODE {mode}
<TRACK
MAINSEND {int(not send)} 0
PANLAWFLAGS 3
VOLPAN 1 0 -1 -1 1
<{env}
ACT 1 -1
PT 0 {value} 1
>
{item}""", -135


def routing_projects(folder):
    """Isolate each send tap and both folder levels with unequal static gains."""
    for tap, mode in [("post", 0), ("pre_fx", 1), ("pre_fader", 3)]:
        name = "send_" + tap
        header, track = project(folder, name, 0, 0, 0).split("<TRACK", 1)
        item = track[track.index("<ITEM"):].rsplit(">", 2)[0]
        yield name, header + f"""PANLAW 1
PANMODE 3
<TRACK
MAINSEND 0 0
VOLPAN 0.75 0 -1 -1 1
{item}>
<TRACK
MAINSEND 1 0
AUXRECV 0 {mode} 0.5 0 0 0 0 0 0 -1:U 0 -1 ''
<AUXVOLENV
ACT 1 -1
VOLTYPE 0
PT 0 1 1
PT 1.25075 0.5 1
PT 2.125 1 1
>
>
>
""", -135
    header, track = project(folder, "folders", 0, 0, 0).split("<TRACK", 1)
    item = track[track.index("<ITEM"):]
    yield "folders", header + f"""PANLAW 1
PANMODE 3
<TRACK
ISBUS 1 1
VOLPAN 0.5 0 -1 -1 1
>
<TRACK
ISBUS 1 1
VOLPAN 0.75 0 -1 -1 1
>
<TRACK
ISBUS 2 -2
VOLPAN 1 0 -1 -1 1
{item}""", -135


def ideal_pan():
    """Evaluate both channels at every frame, including the balance law's centre corner."""
    for frame in range(4 * RATE):
        t = (frame % (2 * RATE)) / (2 * RATE)
        if frame < 2 * RATE:
            pan = -0.5 + 1.25 * t * t * (3 - 2 * t)
        else:
            pan = 0.75 - 1.25 * (1 - (1 - t) ** 3)
        left, right = (0.175, 0.075) if frame % (2 * RATE) < RATE else (0.075, 0.175)
        yield left * min(1, 1 - pan)
        yield right * min(1, 1 + pan)


def residual_db(actual, reference):
    error = math.fsum((x - y) ** 2 for x, y in zip(actual, reference, strict=True)) / len(actual)
    return 10 * math.log10(error) if error else -math.inf


def compare(folder, daw, reaper, config):
    with wave.open(str(folder / "dc.wav"), "wb") as audio:
        audio.setparams((2, 2, RATE, 0, "NONE", "NONE"))
        audio.writeframes(struct.pack("<hh", 16384, 16384) * (4 * RATE))
    failed = []
    projects = [(name, project(folder, name, shape, tension, fader), limit)
                for name, shape, tension, fader, limit in CASES]
    projects.append(("cancellation", cancellation(folder), -310))
    projects.extend(pan_projects(folder))
    projects.extend(routing_projects(folder))
    for name, text, limit in projects:
        rpp = folder / f"{name}.rpp"
        rpp.write_text(text, encoding="utf-8")
        output = folder / f"{name}-daw.wav"
        for command in ([reaper, "-newinst", "-nosplash", "-cfgfile", config, "-renderproject", rpp],
                        [daw, "render", rpp, output]):
            subprocess.run(command, timeout=45, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                           creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        reference = samples(folder / f"{name}.wav")
        actual = samples(output)
        if name == "cancellation":
            if any(x != 2 ** -27 for x in reference):
                raise ValueError("Reference failed to preserve the quiet track")
        elif name not in {case[0] for case in CASES}:
            if max(reference) < 0.1:
                raise ValueError(f"Missing channel input in {name}")
        elif max(reference) < 0.12 or min(reference) > 0.07:
            raise ValueError(f"Missing reference automation in {name}")
        residual = residual_db(actual, reference)
        if name == "pan_curve":
            # REAPER's offline block interpolation smooths the centre crossing.
            # Keep the authored curve as the accuracy criterion and report both.
            print(f"pan_curve vs REAPER {residual:.2f} dBFS RMS")
            print(f"REAPER vs mathematical pan {residual_db(reference, ideal_pan()):.2f} dBFS RMS")
            residual = residual_db(actual, ideal_pan())
            name = "pan vs ideal"
        print(f"{name:12} {residual:7.2f} dBFS RMS   limit {limit}")
        if residual > limit:
            failed.append(name)
    if failed:
        raise SystemExit("Residual too high for " + ", ".join(failed))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--daw", type=Path, default=Path("target/fast/daw.exe"))
    parser.add_argument("--reaper", type=Path, default=Path(os.environ.get("ProgramFiles", "C:/Program Files")) / "REAPER (x64)/reaper.exe")
    parser.add_argument("--config", type=Path, required=True, help="Initialised, disposable REAPER profile (REAPER may update it)")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="daw-envelope-") as tmp:
        compare(Path(tmp), args.daw.resolve(strict=True), args.reaper.resolve(strict=True), args.config.resolve(strict=True))
