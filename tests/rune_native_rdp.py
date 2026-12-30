"""Native Rune RDP test for an offline Linux container with FreeRDP 2 and Tk.

Two independent Xvfb servers model the remote desktop and the XenTerm client.
No host display, system trust changes, shared account or listener is used.
"""

from contextlib import contextmanager, ExitStack
import json
import os
from pathlib import Path
import secrets
import select
import socket
import struct
import subprocess
import sys
import time

from PIL import ImageChops
from rune_native_window_e2e import private_display, poll, require, stop


def identity(directory, env):
    """Generate a one-run CA and leaf. Only the client test receives the CA."""
    certs = directory / "cfg/freerdp/shadow"
    certs.mkdir(parents=True)

    def openssl(*options):
        subprocess.run(["openssl", *options], cwd=certs, env=env, timeout=20,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)

    openssl("req", "-newkey", "rsa:2048", "-x509", "-days", "1", "-nodes",
            "-subj", "/CN=XenTerm temporary test root", "-keyout", "ca.key", "-out", "ca.crt",
            "-addext", "basicConstraints=critical,CA:TRUE",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign")
    openssl("req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost",
            "-keyout", "shadow.key", "-out", "shadow.csr")
    (certs / "ext").write_text(
        "subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=critical,CA:FALSE\n"
        "extendedKeyUsage=serverAuth\nkeyUsage=digitalSignature,keyEncipherment\n",
        encoding="ascii",
    )
    openssl("x509", "-req", "-in", "shadow.csr", "-CA", "ca.crt", "-CAkey", "ca.key",
            "-CAcreateserial", "-days", "1", "-out", "shadow.crt", "-extfile", "ext")
    openssl("verify", "-CAfile", "ca.crt", "-verify_ip", "127.0.0.1", "shadow.crt")
    return certs / "ca.crt"


def expect_rejection(helper, endpoint, env):
    # Without this run's temporary CA, the helper must reject the same server
    # that the full desktop test connects to below. Never print wire messages.
    app = subprocess.Popen([helper, "--stdio"], env=env, stdin=subprocess.PIPE,
                           stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, bufsize=0)
    try:
        require(select.select([app.stdout], [], [], 10)[0] and app.stdout.read(2) == b"\x06\x01",
                "Missing RDP helper handshake")
        request = dict(Start=dict(**endpoint, width=960, height=600, scale=100, read_only=False))
        data = json.dumps(request).encode("utf-8")
        app.stdin.write(struct.pack("<I", len(data)) + data)
        require(select.select([app.stdout], [], [], 15)[0] and app.stdout.read(1) == b"\x04",
                "Expected the untrusted server to be rejected before any display events")
    finally:
        stop(app)
        app.stdin.close()
        app.stdout.close()


@contextmanager
def desktop(profile, client_env, trace, executable):
    require(set(os.listdir("/sys/class/net")) == {"lo"},
            "Use an isolated Linux container with --network=none for RDP")
    root = profile.parent / "remote"
    root.mkdir(mode=0o700)
    env = dict(PATH=client_env["PATH"], HOME=str(root), LANG="C.UTF-8", LC_ALL="C.UTF-8",
               XDG_CONFIG_HOME=str(root / "cfg"), XDG_RUNTIME_DIR=str(root))
    ca = identity(root, env)
    user, token = "xtqa", secrets.token_hex(20)
    sam = root / "identity.sam"
    # FreeRDP's test utility needs an ephemeral value on its command line.
    # This is a fresh synthetic identity valid only inside this container.
    with sam.open("xb") as handle:
        result = subprocess.run(["winpr-hash", "-u", user, "-p", token, "-f", "sam"],
                                cwd=root, env=env, stdout=handle, stderr=subprocess.DEVNULL,
                                timeout=10)
    require(result.returncode == 0 and sam.stat().st_size > 0, "Cannot create test account")

    with ExitStack() as stack:
        display = stack.enter_context(private_display(root, env, trace, "960x600x24"))
        proof = root / "input"
        panel = subprocess.Popen([sys.executable, "-B", Path(__file__).resolve(), "--panel", proof],
                                 env=env, stdout=trace, stderr=trace)
        stack.callback(stop, panel)
        poll(lambda: proof.exists() and proof.read_text() == "pending", "RDP test panel",
             [display, panel])
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        server = subprocess.Popen(
            ["freerdp-shadow-cli", f"/port:{port}", "/bind-address:127.0.0.1",
             "/sec:nla", f"/sam-file:{sam}"],
            env=env, cwd=root, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        stack.callback(stop, server)

        def listening():
            # Do not consume a login attempt or create an extra RDP session.
            rows = Path("/proc/net/tcp").read_text().splitlines()[1:]
            return any(row.split()[1] == f"0100007F:{port:04X}" and row.split()[3] == "0A"
                       for row in rows)

        poll(listening, "FreeRDP loopback listener", [display, panel, server])
        endpoint = dict(host="127.0.0.1", port=port, user=user, password=token)
        expect_rejection(executable.with_name("xenterm-rdp"), endpoint, client_env)
        client_env["SSL_CERT_FILE"] = str(ca)
        config = profile / "sessions.json"
        data = json.loads(config.read_text(encoding="utf-8"))
        data["sessions"].append(dict(**endpoint, id="rdp-lab", kind="rdp", auth="password",
                                     name="RDP · Test", remote_display=dict(
                                         width=960, height=600, mode="fit", scale=100)))
        config.write_text(json.dumps(data), encoding="utf-8")
        yield proof


def helper_pids(app):
    """Check only helper processes belonging to this test's XenTerm."""
    children = set()
    for path in Path(f"/proc/{app.pid}/task").glob("*/children"):
        try:
            children.update(path.read_text().split())
        except FileNotFoundError:
            continue
    return [pid for pid in children if Path(f"/proc/{pid}/exe").resolve().name == "xenterm-rdp"]


def colored_area(image, color):
    mask = None
    for channel, expected in zip(image.split(), color):
        hit = channel.point([255 if abs(value - expected) < 18 else 0 for value in range(256)])
        mask = hit if mask is None else ImageChops.darker(mask, hit)
    rect = mask.getbbox()
    return rect if rect and mask.histogram()[-1] > 20000 else None


def verify(client, target, proof):
    frames = []
    px = client.px
    app = client.processes[-1]

    def box(*bounds):
        return tuple(map(px, bounds))

    def view(label, check):
        path = target / f"rdp-{px(100)}-{label}.png"
        last = None

        def capture():
            nonlocal last
            last = client.capture()
            return last if check(last) else None

        try:
            image = client.wait(capture, f"RDP {label}", timeout=24)
        finally:
            if last is not None:
                last.save(path)
        frames.append(dict(step=label, screen=path.name, size=image.size))
        return image

    def listed(image):
        button = image.crop(box(515, 186, 575, 230))
        return sum(g > 110 and g > 1.5 * r and g > 1.22 * b
                   for r, g, b in button.getdata()) > 500 * client.scale**2

    def marker(image, mode="fit"):
        rect = colored_area(image, (37, 73, 154))
        if rect is None:
            return False
        if mode == "actual":
            expected = min(768, image.width - 96)
        elif mode == "crop":
            expected = image.width * .8
        else:
            expected = (image.height - px(114)) / 600 * 768
        return abs((rect[2] - rect[0]) - expected) <= 6

    client.click(82, 68)
    view("list", listed)
    client.click(541, 210)
    first = view("connected", marker)
    toggle = box(568, 46, 666, 79)

    def changed(image):
        return ImageChops.difference(first.crop(toggle), image.crop(toggle)).getbbox() is not None

    client.click(624, 63)
    view("read-only", changed)
    events = proof.with_suffix(".events")
    client.click(350, 318)
    client.input("key", "Return")
    time.sleep(.35)
    require(proof.read_text() == "pending" and not events.exists(),
            "Read-only desktop received input")
    client.click(624, 63)
    view("control", lambda image: not changed(image))
    for label, x in (("actual", 113), ("crop", 182), ("fit", 42)):
        client.click(x, 63)
        view(label, lambda image: marker(image, label))
    for label, size in (("large", (1040, 690)), ("minimum", (700, 500))):
        client.input("windowsize", client.win, px(size[0]), px(size[1]))
        view(label, lambda image: image.size == tuple(map(px, size)) and marker(image))
    client.click(350, 318)
    client.wait(lambda: proof.read_text() == "clicked", "RDP pointer")
    view("clicked", lambda image: colored_area(image, (125, 74, 28)))
    client.input("key", "Return")
    client.wait(lambda: proof.read_text() == "enter", "RDP Return")
    view("enter", lambda image: colored_area(image, (20, 119, 72)))
    require(events.read_text().splitlines() == ["down", "up", "return"],
            "Expected one complete click and one Return, with no extra inputs")
    require(len(helper_pids(app)) == 1, "Expected a single RDP helper")
    client.click(353, 26)
    view("closed", listed)
    client.wait(lambda: not helper_pids(app), "RDP helper exit")
    return frames


def run_panel(proof):
    import tkinter as tk
    app = tk.Tk()
    app.title("XenTerm RDP test display")
    app.geometry("960x600+0+0")
    app.overrideredirect(True)
    board = tk.Canvas(app, width=960, height=600, bg="#10151d", highlightthickness=0)
    board.pack(fill="both", expand=True)
    board.create_rectangle(0, 0, 960, 68, fill="#18202c", outline="")
    board.create_oval(42, 29, 53, 40, fill="#5eda96", outline="")

    def label(x, y, value, color, size):
        board.create_text(x, y, text=value, fill=color, font=("DejaVu Sans", size), anchor="w")

    label(68, 34, "XENTERM    /    RDP     +     NLA", "#e4edf7", 12)
    label(736, 34, "960 × 600    /    Xvfb", "#a6b7ca", 11)
    label(96, 157, "LOOPBACK     ·     SESSION 01", "#5eda96", 11)
    label(96, 207, "Remote desktop", "#f3f6ff", 30)
    label(96, 252, "Click the panel, then press Enter in the Rune viewer.", "#bdccdf", 14)
    box = board.create_rectangle(96, 296, 864, 434, fill="#25499a", outline="")
    msg = board.create_text(480, 365, text="Waiting for a click", fill="white",
                            font=("DejaVu Sans", 19, "bold"))
    board.create_line(96, 495, 864, 495, fill="#344452")
    label(96, 530, "FreeRDP   /   Isolated test display", "#92a9c3", 12)

    def set_phase(name, caption, color):
        board.itemconfigure(box, fill=color)
        board.itemconfigure(msg, text=caption)
        app.update_idletasks()
        proof.write_text(name)

    def record(name):
        with proof.with_suffix(".events").open("a") as log:
            print(name, file=log)

    def mouse(event):
        record("up")
        if abs(event.x - 480) <= 10 and abs(event.y - 365) <= 10:
            set_phase("clicked", "Pointer received", "#7d4a1c")

    def key(event):
        record("return")
        if proof.read_text() == "clicked":
            set_phase("enter", "Pointer and Enter received", "#147748")

    app.bind("<ButtonPress-1>", lambda _: record("down"))
    app.bind("<ButtonRelease-1>", mouse)
    app.bind("<Return>", key)
    board.focus_force()
    app.update()
    proof.write_text("pending")
    app.mainloop()


if __name__ == "__main__":
    if (len(sys.argv) != 3 or sys.argv[1] != "--panel"
            or set(os.listdir("/sys/class/net")) != {"lo"}):
        sys.exit("Use rune_native_window_e2e.py --rdp in an isolated container")
    run_panel(Path(sys.argv[2]))
