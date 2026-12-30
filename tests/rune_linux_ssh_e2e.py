"""One local Linux OpenSSH server, one disposable profile, real CLI, MCP and Rune.

Build tests/fixtures/rune-linux.Dockerfile into xenterm-rune-lab:alpine-sshd
before running. This test never auto-pulls, opens desktop windows, mounts the
host filesystem, uses a remote Docker engine or changes existing containers.
"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
import uuid

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ed25519

IMAGE = "xenterm-rune-lab:alpine-sshd"
ID = "rune-ssh-fixture"
CASE = "rune_ui::ssh_e2e::linux_openssh_bash_and_monitor"
# The public key is for this process only. The account has no usable password
# login. The server host key is generated in the throwaway container at boot.
START = r"""
set -eu
umask 077
test -n "$TEST_PUBLIC_KEY"
printf 'demo:%s\n' "$(head -c 32 /dev/urandom | base64)" | chpasswd
mkdir -p /home/demo/.ssh /home/demo/projects '/home/demo/文档'
printf '%s\n' "$TEST_PUBLIC_KEY" > /home/demo/.ssh/authorized_keys
printf 'Rune Linux SFTP\n' > /home/demo/fixture.txt
printf 'project\n' > /home/demo/projects/server.txt
printf 'unicode\n' > '/home/demo/文档/目录.txt'
cat > /home/demo/.bash_profile <<'PROFILE'
export LANG=C.UTF-8 LC_ALL=C.UTF-8 HISTFILE=/dev/null
PS1='\u@\h:\w\$ '
PROFILE
chown -R demo:demo /home/demo
ssh-keygen -q -t ed25519 -N '' -f /run/test_host
cat > /run/test_sshd_config <<'CONTROL'
Port 2222
HostKey /run/test_host
PidFile /run/test_sshd.pid
PermitRootLogin no
AllowUsers demo
PasswordAuthentication no
KbdInteractiveAuthentication no
AuthenticationMethods publickey
AllowTcpForwarding no
AllowAgentForwarding no
X11Forwarding no
PrintMotd no
PrintLastLog no
Subsystem sftp internal-sftp
CONTROL
exec /usr/sbin/sshd -D -e -f /run/test_sshd_config
"""


def require(value, reason):
    if not value:
        raise RuntimeError(reason)


def local_engine():
    host = os.environ.get("DOCKER_HOST") or subprocess.check_output(
        ["docker", "context", "inspect", "--format", "{{.Endpoints.docker.Host}}"],
        text=True, timeout=15).strip()
    require(host.startswith(("npipe:////./pipe/", "unix:///")), "Only a local Docker engine is supported")
    return ["docker", "--host", host]


def cli_and_mcp(exe, profile, env):
    base = [exe, "--data-dir", profile]
    cmd = [*base, "cli", "exec", ID, "--json", "--", "pwd"]
    result = subprocess.run(cmd, env=env, timeout=30, capture_output=True)
    require(result.returncode == 0, "CLI could not run pwd on the isolated OpenSSH server")
    result = json.loads(result.stdout)
    require(result["stdout"].strip() == "/home/demo" and result["exit_code"] == 0, "Unexpected Linux home")
    print("PASS: actual CLI -> Linux OpenSSH -> pwd", flush=True)
    messages = [
        dict(jsonrpc="2.0", id=1, method="initialize", params=dict(protocolVersion="2025-06-18",
             capabilities={}, clientInfo=dict(name="rune-linux-qa", version="1"))),
        dict(jsonrpc="2.0", method="notifications/initialized", params={}),
        dict(jsonrpc="2.0", id=2, method="tools/call", params=dict(name="run_command",
             arguments=dict(session_id=ID, command="uname -s", timeout_seconds=10))),
    ]
    result = subprocess.run([*base, "mcp", "serve"], env=env, timeout=30,
        input="".join(json.dumps(m)+"\n" for m in messages), encoding="utf-8", capture_output=True)
    require(result.returncode == 0, "MCP did not exit cleanly")
    response = next(x for x in map(json.loads, result.stdout.splitlines()) if x.get("id") == 2)
    data = response["result"]["structuredContent"]
    require(data["stdout"].strip() == "Linux" and data["exit_code"] == 0, "MCP OS check failed")
    print("PASS: actual stdio MCP -> Linux OpenSSH -> uname", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", required=True, type=Path)
    parser.add_argument("--test-exe", type=Path)
    args = parser.parse_args()
    engine = local_engine()
    env = {k: v for k, v in os.environ.items() if k.upper() not in {
        "ALL_PROXY", "HTTP_PROXY", "HTTPS_PROXY", "XENTERM_DATA_DIR", "MEATSHELL_DATA_DIR",
        "DOCKER_HOST", "DOCKER_CONTEXT", "SSH_AUTH_SOCK",
    }}

    def docker(*arguments, check=True):
        result = subprocess.run([*engine, *arguments], capture_output=True,
                                encoding="utf-8", timeout=30, env=env)
        if check and result.returncode:
            raise RuntimeError("Docker " + str(arguments[0]) + " failed: " + result.stderr[:240])
        return result.stdout.strip()

    require(docker("version", "--format", "{{.Server.Os}}") == "linux", "Linux containers required")
    key = ed25519.Ed25519PrivateKey.generate()
    public = key.public_key().public_bytes(serialization.Encoding.OpenSSH,
                                            serialization.PublicFormat.OpenSSH).decode()
    tag = "rune-qa-" + uuid.uuid4().hex
    with tempfile.TemporaryDirectory(prefix="rune-linux-") as root:
        directory = Path(root)
        identity = directory / "client-key"
        identity.write_bytes(key.private_bytes(serialization.Encoding.PEM,
            serialization.PrivateFormat.OpenSSH, serialization.NoEncryption()))
        identity.chmod(0o600)
        name = docker("run", "--detach", "--rm", "--pull=never", "--name", tag,
            "--hostname", "rune-lab", "--label", "xenterm.qa=" + tag, "--pids-limit", "96",
            "--memory", "256m", "--cpus", "1", "--security-opt", "no-new-privileges",
            "--publish", "127.0.0.1::2222", "--env", "TEST_PUBLIC_KEY=" + public,
            IMAGE, "/bin/sh", "-ec", START)
        require(re.fullmatch("[0-9a-f]{64}", name), "Expected the ephemeral container ID")
        try:
            address = docker("port", name, "2222/tcp")
            require(re.fullmatch(r"127\.0\.0\.1:\d+", address), "Expected a loopback-only mapping")
            for _ in range(40):
                hostkey = docker("exec", name, "sh", "-c",
                    "test -s /run/test_sshd.pid && cat /run/test_host.pub", check=False)
                if hostkey.startswith("ssh-ed25519 "):
                    break
                time.sleep(0.1)
            else:
                raise RuntimeError("OpenSSH did not become ready in the local test container")
            profile = directory / "profile"
            profile.mkdir()
            (profile / "known_hosts").write_text(address + " " + " ".join(hostkey.split()[:2]) + "\n",
                                                 encoding="utf-8")
            session = dict(id=ID, name="OpenSSH · Alpine Linux", kind="ssh", auth="key",
                           host="127.0.0.1", port=int(address.split(":")[1]), user="demo",
                           private_key_path=str(identity), group="lab", encoding="UTF-8",
                           ssh_options=dict(term="screen-256color", keepalive_ms=5000,
                                            connect_timeout_ms=8000, disable_proxy=True))
            (profile / "sessions.json").write_text(json.dumps(dict(
                sessions=[session], defaults_rev=999, mcp_enabled=True, mcp_access_mode="restricted",
                mcp_use_saved_credentials=True, mcp_allow_commands=True, mcp_allow_file_transfers=False,
            )), encoding="utf-8")
            cli_and_mcp(args.exe.resolve(), profile, env)
            if args.test_exe:
                env["XT_RUNE_LINUX_PROFILE"] = str(profile)
                result = subprocess.run([args.test_exe.resolve(), "--exact", "--ignored",
                    "--nocapture", "--test-threads=1", CASE], env=env, timeout=95,
                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
                print(result.stdout, flush=True)
                require(result.returncode == 0 and "1 passed; 0 failed" in result.stdout,
                        "Linux Rune test did not pass")
        finally:
            # Stop only the ID created here, never a caller-supplied name.
            if docker("inspect", "--format", '{{index .Config.Labels "xenterm.qa"}}', name,
                      check=False) == tag:
                docker("stop", "--time", "3", name)
            require(not docker("ps", "-aq", "--filter", "id=" + name), "Test container did not exit")
            print("PASS: test container removed", flush=True)


if __name__ == "__main__":
    main()
