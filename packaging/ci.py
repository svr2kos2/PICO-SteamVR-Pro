"""Package a checked Windows build and its two Android components for GitHub Actions."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target" / "packages"
COMPONENTS = {"headset": "Headset", "input": "Input-Optional"}


def android_tool(name):
    return Path(os.environ["ANDROID_HOME"]) / "build-tools" / "35.0.0" / name


def signer(*args):
    java = Path(os.environ["JAVA_HOME"]) / "bin/java.exe"
    return subprocess.check_output(
        [java, "-jar", android_tool("lib/apksigner.jar"), *args], text=True, encoding="utf-8"
    )


def certificate(path, debug):
    info = signer("verify", "--print-certs", path)
    if not debug and "CN=Android Debug" in info:
        raise ValueError("Release APK uses the debug key")
    digests = re.findall(r"^Signer #\d+ certificate SHA-256 digest: ([\da-fA-F]{64})\s*$", info, re.M)
    if len(digests) != 1:
        raise ValueError(f"Expected one APK signer for {path.name}")
    return digests[0].lower()


def check_pair(paths, *, debug, version=None, fingerprint=None):
    versions = set()
    for component in COMPONENTS:
        apk = paths[component]
        info = subprocess.check_output([android_tool("aapt.exe"), "dump", "badging", apk],
                                       text=True, encoding="utf-8", errors="replace")
        package = re.search(r"^package: name='([^']+)' versionCode='(\d+)' versionName='([^']+)'", info, re.M)
        if not package or package[1] != f"moe.svr.psvrp.{component}":
            raise ValueError(f"Unexpected application ID in {apk.name}")
        if ("application-debuggable" in info.splitlines()) != debug:
            raise ValueError(f"Unexpected debuggable setting in {apk.name}")
        if int(package[2]) < 1 or (version and package[3] != version):
            raise ValueError(f"Unexpected version in {apk.name}")
        versions.add((package[2], package[3]))
        if debug or fingerprint:
            digest = certificate(apk, debug)
            if fingerprint and digest != fingerprint:
                raise ValueError(f"Wrong signing certificate in {apk.name}")
            fingerprint = digest
    if len(versions) != 1:
        raise ValueError("Headset and input versions differ")
    with zipfile.ZipFile(paths["headset"]) as archive:
        if debug or fingerprint:
            if (archive.namelist().count("assets/input.apk") != 1 or
                    archive.read("assets/input.apk") != paths["input"].read_bytes()):
                raise ValueError("Expected a byte-identical signed input APK in the headset APK")
        elif "assets/input.apk" in archive.namelist():
            raise ValueError("Unsigned release already contains a companion")
    print(f"Verified {versions.pop()} ({'debug' if debug else 'release'})")


def check_tag(tag):
    if not re.fullmatch(r"v(?:0|[1-9]\d*)(?:\.(?:0|[1-9]\d*)){2}", tag, re.ASCII):
        raise ValueError("Expected a vX.Y.Z tag")
    version = tag[1:]
    panel = ROOT / "pc/panel"
    for path, key in [(ROOT / "Cargo.toml", "workspace"), (panel / "src-tauri/Cargo.toml", None)]:
        config = tomllib.loads(path.read_text(encoding="utf-8"))
        if (config[key] if key else config)["package"]["version"] != version:
            raise ValueError(f"{path} does not match {tag}")
    for path in [panel / "package.json", panel / "src-tauri/tauri.conf.json"]:
        if json.loads(path.read_text(encoding="utf-8"))["version"] != version:
            raise ValueError(f"{path} does not match {tag}")
    return version


def checksums(directory):
    with (directory / "SHA256SUMS.txt").open("x", encoding="ascii", newline="\n") as output:
        for path in sorted(directory.iterdir()):
            if path.suffix in {".zip", ".apk"}:
                output.write(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n")


def prepare(tag):
    version = check_tag(tag) if tag else None
    for variant in ("debug", "release"):
        paths = {}
        for name in COMPONENTS:
            module = ROOT / "android" / ("input" if name == "input" else "")
            apk, = (module / "build/outputs/apk" / variant).glob("*.apk")
            paths[name] = apk
        subprocess.run(["pwsh", "-NoProfile", "-File", ROOT / "packaging/check.ps1",
                        "-Distribution", "-ApkPath", paths["headset"], "-InputApkPath", paths["input"]],
                       check=True)
        check_pair(paths, debug=variant == "debug", version=version if variant == "release" else None)
        if (variant == "release") == bool(tag):
            selected = paths

    dest = OUT / ("unsigned" if tag else "preview")
    dest.mkdir(parents=True, exist_ok=False)
    with zipfile.ZipFile(dest / "PSVRP-Windows-x64.zip", "x", zipfile.ZIP_DEFLATED) as archive:
        for file in sorted((ROOT / "dist").rglob("*")):
            if file.is_file():
                archive.write(file, file.relative_to(ROOT / "dist"))
    for component, label in COMPONENTS.items():
        if not tag and component == "input":
            continue
        suffix = "-unsigned" if tag else ""
        shutil.copyfile(selected[component], dest / f"PSVRP-{label}{suffix}.apk")
    if not tag:
        checksums(dest)


def embed(headset, companion, temp):
    combined = Path(temp) / "combined.apk"
    aligned = Path(temp) / "aligned.apk"
    shutil.copyfile(headset, combined)
    with zipfile.ZipFile(combined, "a") as archive:
        archive.write(companion, "assets/input.apk", compress_type=zipfile.ZIP_STORED)
    subprocess.run([android_tool("zipalign.exe"), "-P", "16", "4", combined, aligned], check=True)
    return aligned


def sign(tag):
    version = check_tag(tag)
    expected = os.environ["APK_CERT_SHA256"].replace(":", "").strip().lower()
    if not re.fullmatch("[a-f0-9]{64}", expected):
        raise ValueError("Set the release certificate SHA-256 fingerprint")
    src, dest = OUT / "unsigned", OUT / "release"
    paths = {k: src / f"PSVRP-{v}-unsigned.apk" for k, v in COMPONENTS.items()}
    check_pair(paths, debug=False, version=version)
    dest.mkdir(parents=True, exist_ok=False)
    signed = {}
    with tempfile.TemporaryDirectory() as temp:
        key = Path(temp) / "release.jks"
        key.write_bytes(base64.b64decode(os.environ.pop("APK_KEYSTORE_BASE64"), validate=True))
        for component in ("input", "headset"):
            apk = paths[component]
            output = dest / f"PSVRP-{version}-{COMPONENTS[component]}.apk"
            if component == "input":
                output = Path(temp) / "input.apk"
            else:
                apk = embed(apk, signed["input"], temp)
            signer("sign", "--ks", key, "--ks-key-alias", os.environ["APK_KEY_ALIAS"],
                   "--ks-pass", "env:APK_STORE_PASSWORD", "--key-pass", "env:APK_KEY_PASSWORD",
                   "--v4-signing-enabled", "false", "--out", output, apk)
            signed[component] = output
        check_pair(signed, debug=False, version=version, fingerprint=expected)
    shutil.copyfile(src / "PSVRP-Windows-x64.zip", dest / f"PSVRP-{version}-Windows-x64.zip")
    checksums(dest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("prepare").add_argument("--tag")
    commands.add_parser("sign").add_argument("--tag", required=True)
    args = parser.parse_args()
    (prepare if args.command == "prepare" else sign)(args.tag)
