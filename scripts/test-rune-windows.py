"""Verify a built Rune Windows preview without opening a native window.

Use the same Cargo cache/toolchain as build-rune-preview.ps1. The Rust UI tests
use the production App with headless events and GPU rendering. Python suites
exercise the actual preview executable, using only local temporary profiles.
"""
import argparse
import csv
import hashlib
from importlib.metadata import version
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
# Version managers can repoint a Windows "current" junction between
# stages. Resolve only the containing directory so a venv launcher remains
# the interpreter for every child, including the Rust SSH fixture.
PYTHON = str(Path(sys.executable).parent.resolve(strict=True) / Path(sys.executable).name)
TARGET = ROOT / "target"
BIN = TARGET / "rune-preview" / "debug"
FEATURES = "rune-ui,remote-mcp,remote-desktop"
PROFILE_TEST = "config::config::profile_preflight::tests::simultaneous_mcp_and_tunnel_loads_keep_the_profile_readable"
SSH_TEST = "rune_ui::ssh_e2e::real_ssh_pty_cursor_and_resize"
VNC_TEST = "rune_ui::vnc_e2e::vnc_raw_pixels_and_input"
TELNET_TEST = "rune_ui::telnet_e2e::telnet_negotiates_dimensions_and_split_chinese_text"
SUITES = (
    "ssh_stack", "ssh_jump_chain", "ssh_proxy", "cli_exec", "stdio_mcp",
    "dynamic_tunnel", "config_import", "config_export", "migration_preview",
    "migration_modes", "access_policy", "execution_log", "remote_mcp",
    "dynamic_tunnel_http",
)


def git(*args):
    return subprocess.check_output(["git", *args], text=True, cwd=ROOT).strip()


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def append_loopback_views(visual, trace):
    """Expose only the named test frames from this run in the offline gallery."""
    path = visual / "scenes.json"
    scenes = json.loads(path.read_text(encoding="utf-8"))
    screens = {name: float(scale) for name, scale in re.findall(
        r"(?:SSH|VNC) frame ((?:ssh|vnc)-e2e-[a-z0-9-]+) \d+x\d+ scale=([0-9.]+)", trace)}
    screens.update({"vnc-e2e-raw": 1, "sftp-e2e-queue": 1.5})
    for name, scale in screens.items():
        with (visual / (name + ".png")).open("rb") as png:
            header = png.read(24)
        require(header[:8] == b"\x89PNG\r\n\x1a\n", "Invalid image " + name)
        width, height = struct.unpack(">II", header[16:24])
        scenes.append(dict(id=name, width=width, height=height, scale=scale, loopback=True))
    template = (ROOT / "scripts" / "rune-visual-gallery.html").read_text(encoding="utf-8")
    slot = "/*__RUNE_SCENES__*/ []"
    require(template.count(slot) == 1, "Unexpected gallery template")
    manifest = json.dumps(scenes)
    path.write_text(manifest, encoding="utf-8")
    (visual / "index.html").write_text(template.replace(slot, manifest), encoding="utf-8")
    return len(screens)


def environment():
    # Never inherit a profile, a route or an option disabling Python asserts.
    env = {k: v for k, v in os.environ.items() if k.upper() not in {
        "ALL_PROXY", "HTTP_PROXY", "HTTPS_PROXY", "XENTERM_DATA_DIR",
        "MEATSHELL_DATA_DIR", "PYTHONOPTIMIZE", "XT_VERSION",
    }}
    env.update(PYTHONUTF8="1", PYTHONDONTWRITEBYTECODE="1",
               XT_TEST_PYTHON=PYTHON, NO_PROXY="127.0.0.1,localhost,::1")
    # Cargo's integration tests may build the main executable as well. Keep
    # that incidental binary out of both user-facing preview directories.
    if Path(env.get("CARGO_TARGET_DIR", TARGET)).resolve() in {TARGET, BIN.parent}:
        env["CARGO_TARGET_DIR"] = str(TARGET / "rune-test-binaries")
        env.setdefault("CARGO_BUILD_BUILD_DIR", str(TARGET))
    git_exe = shutil.which("git.exe")
    if not env.get("XT_BASH") and git_exe:
        bash = Path(git_exe).parent.parent / "bin" / "bash.exe"
        if bash.is_file():
            env["XT_BASH"] = str(bash)
    return env


def run_checks(args, output, data):
    env = environment()
    binary = BIN / "xenterm.exe"
    files = {name: digest(BIN / name) for name in ("xenterm.exe", "xenterm-rdp.exe")}
    data["sha256"] = files
    data["sdk"] = {name: version(name) for name in ("paramiko", "mcp", "cryptography")}
    if args.check_debug:
        for name, value in files.items():
            require(digest(TARGET / "debug" / name) == value, "Outdated debug output: " + name)
    build = subprocess.check_output([binary, "--version"], cwd=ROOT, env=env,
                                    text=True, timeout=15).strip()
    data["build"] = build
    require(build.startswith("xenterm xt-dev-" + data["commit"][:7] + "-T"),
            "Rebuild the Rune preview at the current commit before running tests.")
    print(build, flush=True)

    def execute(label, command, timeout=240, rust=False, exact=None, environment_override=None):
        log = output / (label + ".log")
        stage = {"name": label, "log": log.name}
        data["stages"].append(stage)
        print("Running " + label, flush=True)
        start = time.monotonic()
        try:
            with log.open("wb") as stream:
                result = subprocess.run(command, cwd=ROOT, env=environment_override or env, stdout=stream,
                                        stderr=subprocess.STDOUT, timeout=timeout)
            stage["exit"] = result.returncode
            require(result.returncode == 0, f"{label} failed, see {log}")
            text = log.read_text(encoding="utf-8", errors="replace")
            if rust:
                totals = re.findall(r"test result: ok\. (\d+) passed; 0 failed; (\d+) ignored", text)
                require(totals, "No Rust summary in " + str(log))
                passed, ignored = map(int, totals[-1])
                stage.update(passed=passed, ignored=ignored)
                require(passed > 0 and (exact is None or passed == exact),
                        f"Unexpected executed test count in {log}")
            return text
        finally:
            stage["seconds"] = round(time.monotonic() - start, 2)

    # Read executable names from this Cargo invocation. Never pick an old test
    # binary just because it happens to have the newest timestamp in deps/.
    built = execute("compile", ["cargo", "+" + args.toolchain, "test", "--locked",
        "--offline", "--features", FEATURES, "--bin", "xenterm", "--test",
        "remote_desktop_loopback", "--test", "sftp_browser_state",
        "--no-run", "--message-format=json-render-diagnostics"],
        timeout=3600)
    tests = {}
    for line in built.splitlines():
        if line.startswith('{"reason":"compiler-artifact"'):
            item = json.loads(line)
            if item["profile"]["test"] and item.get("executable"):
                tests[item["target"]["name"]] = item["executable"]
    exe = tests["xenterm"]
    temp = TARGET / "rune-e2e-temp"
    temp.mkdir(exist_ok=True)
    visual = output / "visual"
    visual.mkdir()
    env.update(TEMP=str(temp), TMP=str(temp), TMPDIR=str(temp), XT_VISUAL_DIR=str(visual))
    with tempfile.TemporaryDirectory(dir=temp) as folder:
        info = json.loads(execute("profile", [binary, "--data-dir", folder, "--config-info"]))
        require(info["session_count"] == 0 and Path(folder).samefile(info["data_dir"])
                and binary.samefile(info["executable"]) and build == "xenterm " + info["version"],
                "Unexpected profile, binary or version")
    one = ["--ignored", "--exact", "--nocapture", "--test-threads=1"]
    helper_env = env.copy()
    if args.rdp_cargo_home:
        helper_env["CARGO_HOME"] = str(args.rdp_cargo_home.resolve())
    if args.rdp_build_dir:
        helper_env.update(CARGO_TARGET_DIR=str(args.rdp_build_dir.resolve()),
                          CARGO_BUILD_BUILD_DIR=str(args.rdp_build_dir.resolve()))
    execute("rdp-helper", ["cargo", "+" + args.toolchain, "test", "--offline", "--locked",
        "--manifest-path", "tools/rdp-client/Cargo.toml", "--", "--test-threads=1"],
        rust=True, timeout=3600, environment_override=helper_env)
    execute("unit", [exe, "--test-threads=1"], rust=True, timeout=900)
    execute("sftp-browser", [tests["sftp_browser_state"], "--test-threads=1"], rust=True)
    execute("profile-readers", [exe, *one, PROFILE_TEST], rust=True, exact=1)
    execute("visual", [exe, "--ignored", "--nocapture", "--test-threads=1",
                        "rune_ui::visual::"], rust=True)
    data["scenes"] = len(json.loads((visual / "scenes.json").read_text(encoding="utf-8")))
    with (visual / "caret-metrics.csv").open(encoding="utf-8") as stream:
        rows = list(csv.DictReader(stream))
        data["glyph_samples"] = len(rows)
        data["max_glyph_delta_px"] = max(abs(float(r["centre_delta"])) for r in rows)
    execute("desktop-worker", [tests["remote_desktop_loopback"], "--test-threads=1"], rust=True)
    ssh = execute("ssh-and-sftp", [exe, *one, SSH_TEST], rust=True, exact=1)
    if args.linux_ssh:
        ssh += "\n" + execute("linux-openssh", [PYTHON, "-B", "-u",
            ROOT / "tests" / "rune_linux_ssh_e2e.py", "--exe", binary, "--test-exe", exe],
            rust=True, exact=1)
    frames = re.findall(r"expected=\((\d+),(\d+)\), painted=\((\d+),(\d+)\)", ssh)
    require(frames, "Missing SSH pixel measurements")
    data["ssh_frames"] = len(frames)
    data["max_caret_delta_px"] = [
        max(abs(int(f[i]) - int(f[i + 2])) for f in frames) for i in (0, 1)
    ]
    execute("vnc", [exe, *one, VNC_TEST], rust=True, exact=1)
    vnc = ""
    if args.linux_vnc:
        vnc = execute("linux-x11vnc", [PYTHON, "-B", "-u",
            ROOT / "tests" / "rune_linux_vnc_e2e.py", "--test-exe", exe], rust=True, exact=1)
        if args.linux_ssh:
            for hops in (1, 2):
                vnc += "\n" + execute(f"linux-x11vnc-ssh-{hops}", [PYTHON, "-B", "-u",
                    ROOT / "tests" / "rune_linux_vnc_e2e.py", "--test-exe", exe,
                    "--ssh-hops", str(hops)], rust=True, exact=1)
    execute("telnet", [exe, *one, TELNET_TEST], rust=True, exact=1)
    data["loopback_scenes"] = append_loopback_views(visual, ssh + "\n" + vnc)
    require("headless CLI/MCP requires --data-dir" in subprocess.run(
        [binary, "--config-info"], cwd=ROOT, env=env, capture_output=True,
        timeout=15, text=True).stderr, "Expected an explicit-profile-only Rune binary")

    def suite(name, suffix="", *extra):
        execute(name + suffix, [PYTHON, "-B", "-u",
            ROOT / "tests" / (name + "_e2e.py"), "--exe", binary, *extra])

    for name in SUITES:
        if name == "stdio_mcp":
            suite(name, "", "--desktop-binary")
        else:
            suite(name)
    suite("ssh_jump_chain", "-stage-timeouts", "--stage-timeouts")
    suite("remote_mcp", "-november", "--protocol-version", "2025-11-25")
    require(files == {name: digest(BIN / name) for name in files}, "Preview changed during tests")
    if args.check_debug:
        require(files == {name: digest(TARGET / "debug" / name) for name in files},
                "Debug copy changed during tests")
    require(git("rev-parse", "HEAD") == data["commit"], "Git HEAD changed during tests")
    require(not git("status", "--porcelain"), "Worktree changed during tests")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--toolchain", default="1.99.1-x86_64-pc-windows-msvc")
    parser.add_argument("--check-debug", action="store_true", help="verify both mirrored executables")
    parser.add_argument("--linux-ssh", action="store_true",
                        help="also run CLI, MCP and the Rune UI against the local OpenSSH container")
    parser.add_argument("--linux-vnc", action="store_true",
                        help="verify VNC authentication, click and keyboard over a local virtual X display")
    parser.add_argument("--rdp-cargo-home", type=Path, help="offline registry for the helper workspace")
    parser.add_argument("--rdp-build-dir", type=Path, help="helper workspace build cache")
    args = parser.parse_args()
    require(os.name == "nt" and sys.version_info >= (3, 11), "Windows and Python 3.11+ required")
    require(not git("status", "--porcelain"), "Use a clean checkout for commit-bound evidence")
    commit = git("rev-parse", "HEAD")
    root = TARGET / "rune-checks"
    root.mkdir(exist_ok=True)
    output = Path(tempfile.mkdtemp(dir=root, prefix=commit[:7] + "-"))
    print(output, flush=True)
    data = dict(commit=commit, tree=git("rev-parse", "HEAD^{tree}"), features=FEATURES,
                toolchain=args.toolchain, status="failed", stages=[])
    try:
        run_checks(args, output, data)
        data["status"] = "passed"
    finally:
        report = output / "report.json"
        report.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        print(data["status"], report, flush=True)


if __name__ == "__main__":
    main()
