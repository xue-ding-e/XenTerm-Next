"""Package a verified local Windows debug preview, without publishing it."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target" / "rune-preview" / "debug"
FILES = (
    "xenterm.exe", "xenterm-rdp.exe", "Start-Rune-Preview.cmd",
    "LICENSE", "THIRD_PARTY_NOTICES.md", "licenses/Devicon-MIT",
    "licenses/HeroGPUI-APACHE-2.0", "licenses/HeroGPUI-NOTICE", "licenses/IronRDP-MIT",
)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def require(value, message):
    if not value:
        raise ValueError(message)


def verify_archive(path, hashes, build):
    with tempfile.TemporaryDirectory(prefix="rune-unpacked-") as folder:
        directory = Path(folder)
        with zipfile.ZipFile(path) as archive:
            expected = set(FILES) | {"BUILD.json", "README.txt"}
            require(len(archive.namelist()) == len(expected) and set(archive.namelist()) == expected,
                    "Unexpected archive contents")
            require(archive.testzip() is None, "ZIP verification failed")
            archive.extractall(directory)
        for name, checksum in hashes.items():
            require(digest(directory / name) == checksum, f"Extracted file mismatch: {name}")
        env = {key: value for key, value in os.environ.items() if key.upper() not in {
            "XENTERM_DATA_DIR", "MEATSHELL_DATA_DIR",
        }}
        exe = directory / "xenterm.exe"
        actual = subprocess.check_output([exe, "--version"], env=env, cwd=directory,
                                         timeout=15, text=True).strip()
        require(actual == build, "Extracted version differs from the tested preview")
        profile = directory / "profile"
        info = json.loads(subprocess.check_output(
            [exe, "--data-dir", profile, "--config-info"], env=env, cwd=directory, timeout=15))
        require(info["session_count"] == 0 and profile.samefile(info["data_dir"])
                and exe.samefile(info["executable"]), "Extracted preview selected a different profile")
        # Verify that the companion can initialise its standard I/O protocol,
        # and exits without a connection when stdin ends before Start.
        worker = subprocess.run([directory / "xenterm-rdp.exe", "--stdio"], input=b"",
                                cwd=directory, env=env, capture_output=True, timeout=15)
        require(worker.stdout == bytes([6, 1]) and worker.returncode == 1,
                "RDP companion failed its startup check")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path, help="report.json from test-rune-windows.py")
    args = parser.parse_args()
    report = json.loads(args.report.read_text(encoding="utf-8"))
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    require(report["status"] == "passed" and report["commit"] == head,
            "Run the Windows checks at this revision first")
    require(not subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT),
            "Use the verified clean checkout")
    hashes = {name: digest(BIN / name) for name in FILES}
    for name in ("xenterm.exe", "xenterm-rdp.exe"):
        require(report["sha256"][name] == hashes[name], f"Rebuilt since verification: {name}")
    for name in FILES[2:]:
        require(hashes[name] == digest(ROOT / name), f"Stale distribution file: {name}")
    build = report["build"]
    require(build.startswith("xenterm xt-dev-" + head[:7] + "-T"), "Not a matching dev build")
    metadata = dict(product="XenTerm Rune", platform="windows-x86_64", channel="dev",
                    build=build, commit=head, tree=report["tree"], features=report["features"],
                    sha256=hashes)
    output = ROOT / "target" / "rune-preview" / "packages"
    output.mkdir(exist_ok=True)
    name = f"XenTerm-Rune-{build.split()[1]}-windows-x86_64.zip"
    destination = output / name
    # Allowlist only. Never recurse into a build directory or package an
    # adjacent profile, connection logs, screenshots, PDBs or Cargo caches.
    with tempfile.TemporaryDirectory(dir=output) as staging:
        staged = Path(staging) / name
        with zipfile.ZipFile(staged, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
            for entry in FILES:
                archive.write(BIN / entry, entry)
            archive.writestr("BUILD.json", json.dumps(metadata, indent=2) + "\n")
            note = (ROOT / "docs" / "rune-preview-windows.txt").read_text(encoding="utf-8")
            archive.writestr("README.txt", (build + "\n\n" + note).encode("utf-8-sig"))
        verify_archive(staged, hashes, build)
        staged.replace(destination)
    checksum = digest(destination)
    destination.with_suffix(".zip.sha256").write_text(f"{checksum}  {name}\n", encoding="ascii")
    print(destination)
    print(checksum)


if __name__ == "__main__":
    main()
