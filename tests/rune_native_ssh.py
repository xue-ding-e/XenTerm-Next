"""Measure the live Rune SSH window in a disposable Xvfb with a loopback PTY."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import select
import subprocess
import sys

from PIL import ImageChops


@contextmanager
def loopback(profile, env, trace):
    # The fixed-vocabulary test server accepts only a new process-local token.
    # Never read a real profile, run a host shell or send credentials in argv.
    token = os.urandom(24).hex()
    with subprocess.Popen(
        [sys.executable, "-u", "-B", Path(__file__).with_name("rune_ssh_fixture.py").resolve()],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=trace,
        cwd=profile, env=env, text=True,
    ) as peer:
        try:
            peer.stdin.write(token + "\n")
            peer.stdin.close()
            if not select.select([peer.stdout], [], [], 15)[0]:
                raise RuntimeError("No SSH test endpoint")
            port, key_type, key = json.loads(peer.stdout.readline())
            if not 0 < port < 65536 or key_type != "ssh-rsa":
                raise RuntimeError("Unexpected loopback identity")
            (profile / "known_hosts").write_text(f"127.0.0.1:{port} {key_type} {key}\n",
                                                encoding="ascii")
            session = dict(id="native-ssh", host="127.0.0.1", port=port, user="demo",
                           name="Loopback", kind="ssh", auth="password", password=token,
                           disable_shell_integration=True)
            config = dict(sessions=[session], session_recent=[session["id"]],
                          mcp_enabled=False, defaults_rev=999, font_size=12, language="zh")
            (profile / "sessions.json").write_text(json.dumps(config), encoding="utf-8")
            yield
        finally:
            if peer.poll() is None:
                peer.terminate()
                try:
                    peer.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    peer.kill()


def caret(image, scale, cell, *, panes=False):
    # Crop out title controls and status bar. Require a full cursor border,
    # not just any pixel of the accent colour.
    left, top = round((33 if panes else 310) * scale), round(45 * scale)
    bottom = image.height - round(32 * scale) if panes else round(340 * scale)
    area = image.crop((left, top, image.width - round(33 * scale), bottom))
    colors = area.split()
    mask = None
    for channel, expected in zip(colors, (232, 75, 82)):
        hit = channel.point([255 if abs(v - expected) <= 4 else 0 for v in range(256)])
        mask = hit if mask is None else ImageChops.darker(mask, hit)
    rect = mask.getbbox()
    if not rect:
        return None
    x, y, x2, y2 = rect
    if abs(x2 - x - cell) > 2 or not 10 * scale <= y2 - y <= 28 * scale:
        return None
    return (x + left, y + top, x2 - x, y2 - y)


def prompt_visible(image, box, cell):
    """Require the fixture's prompt before measuring input displacement."""
    cx, cy, _, height = box
    prompt = "demo@rune-lab:~$ "
    left = cx - len(prompt) * cell
    if left < 0:
        return False
    # The shell tab can paint an empty grid (with a real cursor at 0,0)
    # before the first SSH output. Check the beginning, middle and dollar
    # sign, followed by the one blank cell immediately before the cursor.
    def ink(index):
        x = left + index * cell
        sample = image.crop((x + 1, cy + 1, x + cell - 1, cy + height - 1))
        return max(peak for _, peak in sample.getextrema()) >= 90

    return all(ink(i) for i in (0, 4, 7, 10, len(prompt) - 2)) and not ink(len(prompt) - 1)


def measure(client, target):
    frames = []
    scale, px = client.scale, client.px
    cell = px(12 * .6)
    size = (px(700), px(500))
    client.click(541, 210)

    def record(step, x=None, y=None, *, below=None, glyphs=0):
        file = target / f"ssh-{px(100)}-{step}.png"
        last = {}

        def rendered():
            image = client.capture()
            box = caret(image, scale, cell)
            last.update(image=image, caret=box, client=image.size)
            if image.size != size or box is None:
                return None
            cx, cy, _, height = box
            if x is not None and abs(cx - x) > 1:
                return None
            if y is not None and abs(cy - y) > 1:
                return None
            if below is not None and cy <= below:
                return None
            if not glyphs and not prompt_visible(image, box, cell):
                return None
            # Check every echoed cell leading up to the cursor. A separate
            # proportional text run cannot satisfy this at the far end.
            for i in range(1, glyphs + 1):
                start = cx - cell * i
                ink = image.crop((start, cy + 1, start + cell, cy + height - 1))
                if max(peak for _, peak in ink.getextrema()) < 90:
                    return None
            return box

        try:
            box = client.wait(rendered, f"SSH {step} at {x}, {y}", timeout=15)
        except RuntimeError as error:
            if "image" in last:
                last.pop("image").save(file)
            raise RuntimeError(f"{error}; observed {last}") from error
        last["image"].save(file)
        frames.append(dict(step=step, screen=file.name, caret=box,
                           expected_x=x, expected_y=y, cell=cell, client=size))
        return box[:2]

    def keys(*names):
        client.input("key", "--delay", 22, *names)

    x, y = record("prompt")
    keys("l", "s")
    record("ls", x + 2 * cell, y, glyphs=2)
    keys("Return")
    x, y = record("listing", x, below=y)
    keys("p", "w", "d")
    record("pwd", x + 3 * cell, y, glyphs=3)
    keys("Return")
    x, y = record("directory", x, below=y)
    keys(*("m" * 18))
    record("run", x + 18 * cell, y, glyphs=18)
    keys("Left", "Left", "BackSpace")
    record("edit", x + 15 * cell, y, glyphs=15)
    keys("ctrl+u")
    record("cleared", x, y)
    size = (px(1040), px(690))
    client.input("windowsize", client.win, *size)
    x, y = record("resized")
    keys(*("m" * 21))
    record("resized-run", x + 21 * cell, y, glyphs=21)
    keys("ctrl+u")
    size = (px(700), px(500))
    client.input("windowsize", client.win, 320, 240)
    x, y = record("minimum")
    keys("p", "w", "d")
    record("minimum-pwd", x + 3 * cell, y, glyphs=3)
    return frames
