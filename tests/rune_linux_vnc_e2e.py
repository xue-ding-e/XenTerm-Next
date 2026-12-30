"""Authenticated VNC against a disposable Xvfb display. No native windows or mounts."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import re
import select
import socket
import subprocess
import tempfile
import time
import uuid

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ed25519
from rune_linux_ssh_e2e import IMAGE as SSH_IMAGE, local_engine, require

IMAGE = "xenterm-rune-lab:alpine-vnc"
CASE = "rune_ui::vnc_e2e::x11vnc::authenticated_x11vnc_on_virtual_display"
START = r"""
set -eu
umask 077
od -An -tx1 -N4 /dev/urandom | tr -d ' ' > /tmp/test-auth
cat > /tmp/probe.tcl <<'APP'
package require Tk
wm title . "XenTerm VNC test display"
wm geometry . 960x600+0+0
wm overrideredirect . 1
canvas .c -width 960 -height 600 -background "#0e1219" -highlightthickness 0
pack .c -fill both -expand yes
.c create rectangle 0 0 960 56 -fill "#191f29" -outline ""
.c create oval 30 21 44 35 -fill "#43c884" -outline ""
.c create text 56 28 -anchor w -text "X11VNC     /     LINUX" -font {{DejaVu Sans} 11 bold} -fill "#f2f6fa"
.c create text 928 28 -anchor e -text "960 x 600    /    Xvfb" -font {{DejaVu Sans Mono} 10} -fill "#a6bacd"
.c create text 104 133 -text "REMOTE INPUT TEST" -anchor w -font {{DejaVu Sans} 11 bold} -fill "#61ca97"
.c create text 104 178 -text "Linux virtual display" -anchor w -font {{DejaVu Sans} 27 bold} -fill "#f0f6fc"
.c create text 104 233 -text "Click the panel, then press Enter in the Rune viewer." -anchor w -font {{DejaVu Sans} 14} -fill "#aab6c5"
.c create rectangle 104 286 856 416 -tags box -fill "#25499a" -outline ""
.c create text 480 350 -tags result -text "Waiting for a click" -font {{DejaVu Sans} 17 bold} -fill "#ffffff"
.c create line 104 490 856 490 -fill "#364253"
.c create text 104 525 -text "Authenticated VNC    /    Isolated test session" -anchor w -font {{DejaVu Sans Mono} 11} -fill "#aab6c5"
set phase 0
bind .c <ButtonRelease-1> {
    puts "click %x %y"
    flush stdout
    if {$phase == 0 && %x > 460 && %x < 500 && %y > 334 && %y < 366} {
        .c itemconfigure box -fill "#7d4a1c"
        .c itemconfigure result -text "Pointer received"
        set phase 1
    }
}
bind . <Return> {
    puts "enter"
    flush stdout
    if {$phase == 1} {
        .c itemconfigure box -fill "#147748"
        .c itemconfigure result -text "Pointer and Enter received"
        set phase 2
    }
}
focus -force .c
update
close [open /tmp/probe-ready w]
APP
Xvfb "$DISPLAY" -screen 0 960x600x24 -nolisten tcp >/tmp/display.log 2>&1 &
for i in $(seq 1 60); do test -S /tmp/.X11-unix/X98 && break; sleep .05; done
wish /tmp/probe.tcl >/tmp/tk.log 2>&1 &
for i in $(seq 1 60); do test -f /tmp/probe-ready && break; sleep .05; done
if ! test -f /tmp/probe-ready; then cat /tmp/display.log /tmp/tk.log >&2; exit 1; fi
exec x11vnc -display "$DISPLAY" -rfbport 5901 -flag /tmp/test-port -passwdfile /tmp/test-auth -forever -shared -nosel -noipv6 -noshm -noxdamage -quiet
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-exe", required=True, type=Path)
    parser.add_argument("--ssh-hops", type=int, choices=range(17), default=0,
                        help="use an isolated chain of OpenSSH forwarders before x11vnc")
    args = parser.parse_args()
    engine = local_engine()
    env = {k: v for k, v in os.environ.items() if k.upper() not in {
        "ALL_PROXY", "HTTP_PROXY", "HTTPS_PROXY", "XENTERM_DATA_DIR",
        "MEATSHELL_DATA_DIR", "DOCKER_HOST", "DOCKER_CONTEXT", "SSH_AUTH_SOCK",
        "XT_RUNE_VNC_JUMPS", "XT_RUNE_VNC_PORT",
    }}

    def docker(*command, check=True):
        result = subprocess.run([*engine, *command], capture_output=True,
                                encoding="utf-8", timeout=30, env=env)
        if check and result.returncode:
            raise RuntimeError("Docker " + command[0] + " failed: " + result.stderr[:160])
        return result.stdout.strip()

    def stop(container, tag):
        if docker("inspect", "--format", '{{index .Config.Labels "xenterm.qa"}}', container,
                  check=False) == tag:
            docker("stop", "--time", "3", container)
        require(not docker("ps", "-aq", "--filter", "id=" + container), "Test container did not exit")

    def launch(stack, *command):
        tag = "rune-vnc-" + uuid.uuid4().hex
        container = docker("run", "--detach", "--rm", "--pull=never", "--name", tag,
            "--label", "xenterm.qa=" + tag, "--pids-limit", "96",
            "--memory", "256m", "--cpus", "1", "--security-opt", "no-new-privileges", *command)
        require(re.fullmatch("[0-9a-f]{64}", container), "Expected an ephemeral container ID")
        stack.callback(stop, container, tag)
        return container

    def mapped_port(container, port):
        address = docker("port", container, f"{port}/tcp")
        require(re.fullmatch(r"127\.0\.0\.1:\d+", address), "Expected a loopback-only mapping")
        return int(address.split(":")[1])

    with ExitStack() as stack:
        if args.ssh_hops:
            # Only the first sshd is published. The other sshds and the X
            # server share its network namespace and listen on loopback.
            # Reserve the same VNC port on the host to detect direct fallback.
            direct = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_STREAM))
            direct.bind(("127.0.0.1", 0))
            direct.listen(1)
            direct.setblocking(False)
            port = direct.getsockname()[1]
            root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="vnc-hops-")))
            route = []
            for i in range(args.ssh_hops):
                key = ed25519.Ed25519PrivateKey.generate()
                identity = root / f"identity-{i}"
                identity.write_bytes(key.private_bytes(serialization.Encoding.PEM,
                    serialization.PrivateFormat.OpenSSH, serialization.NoEncryption()))
                identity.chmod(0o600)
                public = key.public_key().public_bytes(serialization.Encoding.OpenSSH,
                    serialization.PublicFormat.OpenSSH).decode()
                network = ["--network", "container:" + outer] if i else ["--publish", "127.0.0.1::2222"]
                listen = 2222 + i
                destination = port if i == args.ssh_hops - 1 else listen + 1
                command = SSH_START.replace("@PORT@", str(listen)).replace(
                    "@NEXT@", str(destination)).replace("@LISTEN@", "127.0.0.1" if i else "0.0.0.0")
                hop = launch(stack, *network, "--env", "TEST_PUBLIC_KEY=" + public,
                             SSH_IMAGE, "/bin/sh", "-ec", command)
                if not i:
                    outer = hop
                for _ in range(50):
                    host = docker("exec", hop, "sh", "-c",
                        "test -s /run/test_sshd.pid && cat /run/test_host.pub", check=False)
                    if host.startswith("ssh-ed25519 "):
                        break
                    time.sleep(.1)
                else:
                    raise RuntimeError("OpenSSH jump did not start")
                route.append([listen if i else mapped_port(outer, listen),
                              str(identity), " ".join(host.split()[:2])])
            env["XT_RUNE_VNC_JUMPS"] = json.dumps(route)
            start = START.replace("-rfbport 5901", f"-listen 127.0.0.1 -rfbport {port}")
            container = launch(stack, "--network", "container:" + outer, IMAGE, "/bin/sh", "-ec", start)
            env["XT_RUNE_VNC_PORT"] = str(port)
        else:
            port = 5901
            container = launch(stack, "--hostname", "rune-vnc", "--publish", "127.0.0.1::5901",
                               IMAGE, "/bin/sh", "-ec", START)
            env["XT_RUNE_VNC_PORT"] = str(mapped_port(container, port))
        for _ in range(45):
            if f"PORT={port}" in docker("exec", container, "cat", "/tmp/test-port", check=False):
                break
            time.sleep(0.1)
        else:
            raise RuntimeError("x11vnc failed to start: " + docker("logs", container, check=False)[-180:])
        # An ephemeral secret is shared only over pipes, never CLI arguments or logs.
        secret = docker("exec", container, "cat", "/tmp/test-auth")
        require(re.fullmatch("[a-f0-9]{8}", secret), "Missing isolated VNC credentials")
        result = subprocess.run([args.test_exe.resolve(), "--exact", "--ignored",
            "--nocapture", "--test-threads=1", CASE], input=secret+"\n", env=env, timeout=65,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
        require(secret not in result.stdout, "Test credential appeared in the output")
        print(result.stdout, flush=True)
        if args.ssh_hops:
            require(not select.select([direct], [], [], 0)[0], "VNC attempted direct fallback")
            print(f"OpenSSH hops: {args.ssh_hops}, direct connections: 0")
        received = docker("exec", container, "cat", "/tmp/tk.log", check=False)
        print("Remote Tk:", [line for line in received.splitlines()
                             if re.fullmatch(r"click \d+ \d+|enter", line)], flush=True)
        require(result.returncode == 0 and "1 passed; 0 failed" in result.stdout, "x11vnc test failed")
        require(re.search(r"click \d+ \d+\nenter", received), "No remote pointer and key sequence")
    print("PASS: isolated test containers removed")


SSH_START = r"""
set -eu
umask 077
printf 'demo:%s\n' "$(head -c 32 /dev/urandom | base64)" | chpasswd
mkdir -p /home/demo/.ssh
printf '%s\n' "$TEST_PUBLIC_KEY" > /home/demo/.ssh/authorized_keys
chown -R demo:demo /home/demo/.ssh
ssh-keygen -q -t ed25519 -N '' -f /run/test_host
cat > /run/test_sshd_config <<'CONTROL'
Port @PORT@
ListenAddress @LISTEN@
HostKey /run/test_host
PidFile /run/test_sshd.pid
PermitRootLogin no
AllowUsers demo
PasswordAuthentication no
KbdInteractiveAuthentication no
AuthenticationMethods publickey
AllowTcpForwarding local
PermitOpen 127.0.0.1:@NEXT@
AllowAgentForwarding no
X11Forwarding no
MaxSessions 0
CONTROL
exec /usr/sbin/sshd -D -e -f /run/test_sshd_config
"""


if __name__ == "__main__":
    main()
