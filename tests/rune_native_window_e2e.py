"""Native Linux window smoke test on a new, private Xvfb display.

The Openbox rule requests an undersized client at map time. Query the live
window's size hints and client geometry, then capture only that client.
The default test injects no input. Optional actions run on a private Xvfb
display. SSH and RDP use disposable peers on loopback.
"""
import argparse
from contextlib import ExitStack, contextmanager
import io
import json
import os
from pathlib import Path
import re
import select
import subprocess
import sys
import tempfile
import time


def require(value, reason):
    if not value:
        raise RuntimeError(reason)


def reserve_profile(root, tree=False):
    prefix = root / "profile"
    prefix.mkdir(mode=0o700)
    entries = [
        dict(id="test-" + str(i), name="Developer workspace " + str(i), kind="ssh",
             host=f"192.0.2.{i}", port=22, auth="password", user="demo",
             group="Lab " + str(i % 3 + 1))
        for i in range(1, 14)
    ]
    config = {
        "sessions": entries, "session_recent": [s["id"] for s in entries],
        "language": "zh", "mcp_enabled": False, "defaults_rev": 999,
    }
    if tree:
        # One connection occurs in four branches. Leave enough vertical
        # space at minimum size for both groups and a real drag target.
        entries[0].update(name="Alpha", group="Lab")
        entries[1].update(name="Beta", group="Ops")
        config.update(sessions=entries[:2], groups=["Lab", "Ops"],
                      session_favorites=["test-1"], session_recent=["test-1"],
                      connection_counts={"test-1": [[int(time.time()) // 86400, 2]]})
    (prefix / "sessions.json").write_text(json.dumps(config), encoding="utf-8")
    return prefix


def poll(read, what, processes, timeout=25):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        for process in processes:
            require(process.poll() is None, f"{what}: process exited with {process.returncode}")
        result = read()
        if result:
            return result
        time.sleep(.1)
    raise RuntimeError("Timed out waiting for " + what)


def stop(proc):
    if proc and proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)


class Client:
    """Limit native input and screenshots to this test's new Xvfb client."""

    def __init__(self, env, win, scale, trace, processes):
        server, _, app = processes
        require(server.args[0] == "Xvfb" and "-displayfd" in server.args
                and env["XAUTHORITY"] == server.args[server.args.index("-auth") + 1]
                and re.fullmatch(r":\d+", env["DISPLAY"]), "Expected private Xvfb")
        self.env, self.win, self.scale = env, win, scale
        self.trace, self.processes = trace, processes
        require(int(self.input("getwindowpid", win)) == app.pid, "Test window PID mismatch")

    def px(self, value):
        return round(value * self.scale)

    def run(self, *args):
        require(all(proc.poll() is None for proc in self.processes), "X11 test process exited")
        return subprocess.check_output(args, env=self.env, stderr=self.trace, timeout=8)

    def input(self, *args):
        return self.run("xdotool", *map(str, args))

    def point(self, x, y):
        return ["mousemove", "--window", self.win, self.px(x), self.px(y)]

    def click(self, x, y):
        self.input(*self.point(x, y), "click", 1, *self.point(690, 485))

    def capture(self):
        from PIL import Image
        with Image.open(io.BytesIO(self.run("import", "-window", self.win, "png:-"))) as picture:
            return picture.convert("RGB")

    def wait(self, predicate, label, timeout=7):
        return poll(predicate, label, self.processes, timeout=timeout)


@contextmanager
def private_display(root, env, trace, geometry="2200x1500x24"):
    # -displayfd allocates an unused display, avoiding the caller's
    # screen. Restrict access with an ephemeral local cookie.
    cookie = root / "auth"
    cookie.touch(mode=0o600)
    token = os.urandom(16).hex()
    subprocess.run(["xauth", "-f", cookie, "source", "-"],
                   input=f"add :0 MIT-MAGIC-COOKIE-1 {token}\n",
                   text=True, env=env, check=True, stderr=trace)
    env["XAUTHORITY"] = str(cookie)
    server = subprocess.Popen(
        ["Xvfb", "-displayfd", "1", "-screen", "0", geometry,
         "-nolisten", "tcp", "-auth", str(cookie), "-noreset"],
        env=env, stdout=subprocess.PIPE, stderr=trace, text=True)
    try:
        require(select.select([server.stdout], [], [], 10)[0], "No new Xvfb display")
        number = server.stdout.readline().strip()
        require(number.isdigit(), "Xvfb did not allocate a display")
        env["DISPLAY"] = ":" + number
        if number != "0":
            subprocess.run(["xauth", "-f", cookie, "source", "-"],
                input=f"add :{number} MIT-MAGIC-COOKIE-1 {token}\n",
                text=True, env=env, check=True, stderr=trace)
        del token
        yield server
    finally:
        stop(server)


def check(args, scale):
    require(sys.platform.startswith("linux"), "The native test requires Linux")
    target = args.output.resolve()
    target.mkdir(parents=True, exist_ok=True)
    name = "window-" + str(round(100 * scale))
    with tempfile.TemporaryDirectory(prefix="rune-screen-") as tmp:
        root = Path(tmp)
        profile = reserve_profile(root, args.tree)
        env = {k: v for k, v in os.environ.items() if k in (
            "PATH", "LANG", "LC_ALL", "VK_ICD_FILENAMES", "LIBGL_ALWAYS_SOFTWARE",
        )}
        env.update(HOME=str(root), XDG_RUNTIME_DIR=str(root), RUNE_UNIX_BACKEND="x11",
                   WINIT_X11_SCALE_FACTOR=str(scale), LANG="C.UTF-8", LC_ALL="C.UTF-8")
        rc = root / "rc.xml"
        rc.write_text('''<openbox_config xmlns="http://openbox.org/3.4/rc">
<applications><application class="*">
<position force="yes"><x>24</x><y>20</y></position>
<size><width>320</width><height>240</height></size>
</application></applications></openbox_config>''', encoding="utf8")
        server = wm = app = None
        log = target / (name + ".log")
        with log.open("wb") as trace, ExitStack() as resources:
            if args.ssh or args.panes:
                from rune_native_ssh import loopback
                resources.enter_context(loopback(profile, env, trace))
            if args.rdp:
                from rune_native_rdp import desktop
                proof = resources.enter_context(desktop(profile, env, trace, args.exe.resolve()))
            try:
                server = resources.enter_context(private_display(root, env, trace))

                def query(*command):
                    return subprocess.check_output(command, env=env, text=True,
                                                   timeout=10, stderr=trace)
                wm = subprocess.Popen(["openbox", "--config-file", str(rc)], env=env,
                                      stdout=trace, stderr=trace)
                poll(lambda: "window id #" in query("xprop", "-root", "_NET_SUPPORTING_WM_CHECK"),
                     "Openbox", [server, wm])
                app = subprocess.Popen([args.exe.resolve(), "--data-dir", profile], env=env,
                                       stdout=trace, stderr=trace)
                def window():
                    clients = re.findall(r"0x[0-9a-fA-F]+", query("xprop", "-root", "_NET_CLIENT_LIST"))
                    for win in clients:
                        if re.search(r"=\s*" + str(app.pid) + r"\b", query("xprop", "-id", win, "_NET_WM_PID")):
                            return win
                        title = query("xprop", "-id", win, "WM_NAME", "_NET_WM_NAME")
                        if "XenTerm" in title:
                            return win
                win = poll(window, "Rune client", [server, wm, app])
                hints = query("xprop", "-id", win, "WM_NORMAL_HINTS")
                size = re.search(r"minimum size:\s*(\d+) by (\d+)", hints)
                require(size, "No native minimum size in hints: " + hints)
                declared = tuple(map(int, size.groups()))
                expected = (round(700 * scale), round(500 * scale))
                require(declared == expected, f"Native hints {declared} differ from {expected}")
                def geometry():
                    info = query("xwininfo", "-id", win)
                    return tuple(map(int, re.findall(r"(?:Width|Height):\s*(\d+)", info)[:2]))
                poll(lambda: geometry() == expected, f"Openbox clamp {geometry()} -> {expected}",
                     [server, wm, app], timeout=5)
                from PIL import Image, ImageChops
                image_file = target / (name + ".png")
                def rendered():
                    subprocess.run(["import", "-window", win, str(image_file)], env=env,
                                   stdout=trace, stderr=trace, check=True, timeout=10)
                    with Image.open(image_file) as picture:
                        require(picture.size == expected, "Captured a different client size")
                        pixels = picture.convert("RGB").getdata()
                        return sum(g > 110 and g > 1.5 * r and g > 1.22 * b
                                   for r, g, b in pixels) > 1000 * scale * scale
                poll(rendered, "painted connection table", [server, wm, app])
                # Compare the text regions of the first usable frame and
                # settled frame. Missing Han glyphs initially appeared as
                # replacement boxes until the asynchronous fallback loaded.
                with Image.open(image_file) as picture:
                    first = picture.convert("RGB")
                time.sleep(1.4)
                require(rendered(), "Connection table disappeared after initial paint")
                with Image.open(image_file) as picture:
                    stable = picture.convert("RGB")
                delta = ImageChops.difference(first, stable)
                for area in [(187, 98, 214, 128), (515, 190, 570, 228)]:
                    box = tuple(round(x * scale) for x in area)
                    require(not delta.crop(box).getbbox(), "First-frame glyphs changed")
                result = dict(scale=scale, requested=[320, 240], hints=declared,
                              client=geometry(), screen=image_file.name)
                if args.tree or args.ssh or args.rdp or args.panes:
                    client = Client(env, win, scale, trace, [server, wm, app])
                if args.tree:
                    from rune_native_tree import exercise
                    result["tree"] = exercise(client, target, stable)
                if args.ssh:
                    from rune_native_ssh import measure
                    result["ssh"] = measure(client, target)
                if args.rdp:
                    from rune_native_rdp import verify
                    result["rdp"] = verify(client, target, proof)
                if args.panes:
                    from rune_native_panes import exercise
                    result["panes"] = exercise(client, target)
                return result
            finally:
                for process in (app, wm):
                    stop(process)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--tree", action="store_true",
                      help="Also drive alias, fold and drag interactions with xdotool in Xvfb")
    mode.add_argument("--ssh", action="store_true",
                      help="Drive the native SSH grid with xdotool and a private Paramiko peer")
    mode.add_argument("--rdp", action="store_true",
                      help="Check strict TLS, NLA and RDP input on a second private Xvfb")
    mode.add_argument("--panes", action="store_true",
                      help="Split, resize and refocus real SSH PTYs in the private display")
    args = parser.parse_args()
    results = []
    for scale in (1., 1.25, 1.5, 2.):
        result = check(args, scale)
        print(json.dumps(result), flush=True)
        results.append(result)
    (args.output / "x11-sizes.json").write_text(json.dumps(results, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
