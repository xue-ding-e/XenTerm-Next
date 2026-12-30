"""Authenticated VNC against a disposable Xvfb display. No native windows or mounts."""
import argparse
import os
from pathlib import Path
import re
import subprocess
import time
import uuid

from rune_linux_ssh_e2e import local_engine, require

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
    args = parser.parse_args()
    engine = local_engine()
    env = {k: v for k, v in os.environ.items() if k.upper() not in {
        "ALL_PROXY", "HTTP_PROXY", "HTTPS_PROXY", "XENTERM_DATA_DIR",
        "MEATSHELL_DATA_DIR", "DOCKER_HOST", "DOCKER_CONTEXT", "SSH_AUTH_SOCK",
    }}

    def docker(*command, check=True):
        result = subprocess.run([*engine, *command], capture_output=True,
                                encoding="utf-8", timeout=30, env=env)
        if check and result.returncode:
            raise RuntimeError("Docker " + command[0] + " failed: " + result.stderr[:160])
        return result.stdout.strip()

    tag = "rune-vnc-" + uuid.uuid4().hex
    container = docker("run", "--detach", "--rm", "--pull=never", "--name", tag,
        "--hostname", "rune-vnc", "--label", "xenterm.qa=" + tag, "--pids-limit", "96",
        "--memory", "256m", "--cpus", "1", "--security-opt", "no-new-privileges",
        "--publish", "127.0.0.1::5901", IMAGE, "/bin/sh", "-ec", START)
    require(re.fullmatch("[0-9a-f]{64}", container), "Expected an ephemeral container ID")
    try:
        address = docker("port", container, "5901/tcp")
        require(re.fullmatch(r"127\.0\.0\.1:\d+", address), "Expected a loopback-only mapping")
        for _ in range(45):
            if "PORT=5901" in docker("exec", container, "cat", "/tmp/test-port", check=False):
                break
            time.sleep(0.1)
        else:
            raise RuntimeError("x11vnc failed to start: " + docker("logs", container, check=False)[-180:])
        # An ephemeral secret is shared only over pipes, never CLI arguments or logs.
        secret = docker("exec", container, "cat", "/tmp/test-auth")
        require(re.fullmatch("[a-f0-9]{8}", secret), "Missing isolated VNC credentials")
        env["XT_RUNE_VNC_PORT"] = address.split(":")[1]
        result = subprocess.run([args.test_exe.resolve(), "--exact", "--ignored",
            "--nocapture", "--test-threads=1", CASE], input=secret+"\n", env=env, timeout=65,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
        require(secret not in result.stdout, "Test credential appeared in the output")
        print(result.stdout, flush=True)
        received = docker("exec", container, "cat", "/tmp/tk.log", check=False)
        print("Remote Tk:", [line for line in received.splitlines()
                             if re.fullmatch(r"click \d+ \d+|enter", line)], flush=True)
        require(result.returncode == 0 and "1 passed; 0 failed" in result.stdout, "x11vnc test failed")
    finally:
        if docker("inspect", "--format", '{{index .Config.Labels "xenterm.qa"}}', container,
                  check=False) == tag:
            docker("stop", "--time", "3", container)
        require(not docker("ps", "-aq", "--filter", "id=" + container), "Test container did not exit")
        print("PASS: Xvfb test container removed")


if __name__ == "__main__":
    main()
