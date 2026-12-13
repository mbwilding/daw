"""Check VST3 automation against both an analytical signal and isolated REAPER renders."""
import argparse
import base64
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import wave

from compare_reaper import RATE, project, residual_db, samples


CID = "5A1D00014441575447414E3100000001"
PULSE = "PT 0 0.75 1\nPT 1.25075 0.5 1\nPT 1.2515 0.75 1"
RAMP = "PT 0 0.75 0\nPT 1 0.5 0\nPT 2 0.75 0"


def fixture(folder, name):
    header, track = project(folder, name, 0, 0, 0).split("<TRACK", 1)
    media = track[track.index("<ITEM"):]
    send = name == "send"
    if send:
        media = media.rsplit(">", 1)[0] + "<TRACK\nAUXRECV 0 0 0.5 0 0 0 0 0 0 -1:U 0 -1 ''\n>\n>\n"
    # Mode changes the plug-in's note names, leaving the gain reference intact.
    mode = "<PARMENV 1 0 1 0\nACT 1 -1\nPT 0 0 1\nPT 1.3 1 1\nPT 1.9 0 1\n>\n" if name == "multi" else ""
    # REAPER VST3 stereo pin masks and length-prefixed component/controller state.
    state = b"gain=0\nmode=0\n"
    body = struct.pack("<II", len(state), 1) + state + bytes(8)
    pins = struct.pack("<IIIQQIQQIII", 812003569, 0xFEED5EEE, 2, 1, 2, 2, 1, 2, len(body), 1, 0xffff)
    return header + f"""<TRACK
VOLPAN 1 0 -1 -1 1
MAINSEND {int(not send)} 0
FX 1
<FXCHAIN
BYPASS {int(name == 'bypass')} 0 0
<VST "VST3: Test Gain (daw)" "Test Gain.vst3" 0 "" 812003569{{{CID}}} ""
{base64.b64encode(pins).decode()}
{base64.b64encode(body).decode()}
AAAQAAAA
>
<PARMENV 0 0 1 0.83333333333333
ACT 1 -1
{RAMP if name in ('ramp', 'multi') else PULSE}
>
{mode}WAK 0 0
>
{media}"""


def ideal(name):
    for frame in range(4 * RATE):
        if name in ("ramp", "multi"):
            db = -6 - 18 * max(0, 1 - abs(frame / RATE - 1))
        elif name == "bypass":
            db = 0
        else:
            db = -24 if 60036 <= frame < 60072 else -6
        gain = 10 ** (db / 20) * (0.5 if name == "send" else 1)
        yield 0.5 * gain
        yield 0.25 * gain


def repeat(command, output):
    first = None
    for _ in range(2):
        output.unlink(missing_ok=True)
        subprocess.run(command, check=True, timeout=120, creationflags=subprocess.CREATE_NO_WINDOW)
        current = samples(output)
        if first is not None and current != first:
            raise RuntimeError(f"Repeat changed samples in {output.name}")
        first = current
    return first


def check(args, folder):
    exe = folder / "daw.exe"
    shutil.copyfile(args.daw, exe)
    (folder / "portable").touch()
    (folder / "data").mkdir()
    vst = folder / "vst"
    vst.mkdir()
    plugin = vst / "Test Gain.vst3"
    shutil.copyfile(args.plugin, plugin)
    (folder / "data/plugins.yaml").write_text(
        f"plugins:\n- format: Vst3\n  id: {CID}\n  name: Test Gain\n  vendor: daw\n"
        f"  version: '1.0'\n  path: {json.dumps(plugin.as_posix())}\n", encoding="utf-8")
    cfg = folder / "check.ini"
    cfg.write_text(f"[REAPER]\naudiomode=4\nsplash=0\nlastproject=\nnewprojdo=0\n"
                   f"renderclosewhendone=4\nvstpath64={vst}\n[audioconfig]\nmode=4\ndummy_srate={RATE}\n", encoding="utf-8")
    with wave.open(str(folder / "dc.wav"), "wb") as wav:
        wav.setparams((2, 2, RATE, 0, "NONE", ""))
        wav.writeframes(struct.pack("<hh", 16384, 8192) * (RATE * 4))
    for name in ("pulse", "send", "bypass", "ramp", "multi"):
        rpp = folder / f"{name}.rpp"
        rpp.write_text(fixture(folder, name), encoding="utf-8")
        out = folder / "daw.wav"
        actual = repeat([exe, "render", rpp, out], out)
        ref = repeat([args.reaper, "-newinst", "-nosplash", "-cfgfile", cfg,
                      "-renderproject", rpp], folder / f"{name}.wav")
        a = residual_db(actual, ideal(name))
        b = residual_db(ref, ideal(name))
        diff = residual_db(actual, ref)
        print(f"{name}: daw vs ideal {a:.2f}, REAPER vs ideal {b:.2f}, "
              f"between hosts {diff:.2f} dBFS RMS", flush=True)
        if name in ("ramp", "multi"):
            if a > -96 or b > -45:
                raise RuntimeError("Excessive ramp error")
        elif diff > -140 or any(max(abs(x - y) for x, y in zip(data, ideal(name), strict=True))
                                > 2e-7 for data in (actual, ref)):
            raise RuntimeError(f"Incorrect gain or timing in {name}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--daw", type=Path, default="target/fast/daw.exe")
    parser.add_argument("--plugin", type=Path, default="target/fast/daw_testplug.dll")
    parser.add_argument("--reaper", type=Path, default=Path(os.environ["ProgramFiles"]) / "REAPER (x64)/reaper.exe")
    with tempfile.TemporaryDirectory(prefix="daw-vst3-") as tmp:
        check(parser.parse_args(), Path(tmp))
