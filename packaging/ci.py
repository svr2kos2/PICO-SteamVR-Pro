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

import notices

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
            if not debug:
                subprocess.run([android_tool("zipalign.exe"), "-c", "-P", "16", "4", apk], check=True)
    if len(versions) != 1:
        raise ValueError("Headset and input versions differ")
    with zipfile.ZipFile(paths["headset"]) as archive:
        if debug or fingerprint:
            if (archive.namelist().count("assets/input.apk") != 1 or
                    archive.read("assets/input.apk") != paths["input"].read_bytes()):
                raise ValueError("Expected a byte-identical signed input APK in the headset APK")
        elif "assets/input.apk" in archive.namelist():
            raise ValueError("Unsigned release already contains a companion")
    code, name = versions.pop()
    print(f"Verified {name} ({code}, {'debug' if debug else 'release'})")
    if fingerprint:
        print(f"Both APKs signed by SHA-256 {fingerprint}")
    return code, name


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


def check_increment(code, version, previous_code, previous_version):
    if int(code) <= int(previous_code) or tuple(map(int, version.split("."))) <= tuple(map(int, previous_version.split("."))):
        raise ValueError("Release version and Android versionCode must both increase")


def check_previous_release(version, code):
    # The tag build checks out full history. Only stable release tags count.
    tags = subprocess.check_output(["git", "tag", "--list", "v*"], cwd=ROOT, text=True).splitlines()
    for tag in tags:
        if tag == f"v{version}" or not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
            continue
        script = subprocess.check_output(["git", "show", f"{tag}:android/build.gradle.kts"], cwd=ROOT, encoding="utf-8")
        match = re.search(r"^\s*versionCode\s*=\s*([0-9]+)\s*$", script, re.M)
        if not match:
            raise ValueError(f"Unknown Android versionCode in {tag}")
        check_increment(code, version, match[1], tag[1:])


def checksums(directory):
    with (directory / "SHA256SUMS.txt").open("x", encoding="ascii", newline="\n") as output:
        for path in sorted(directory.iterdir()):
            if path.suffix in {".zip", ".apk"}:
                output.write(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n")


def checked_build(variant, version=None, *, android_only=False):
    paths = {}
    for name in COMPONENTS:
        module = ROOT / "android" / ("input" if name == "input" else "")
        apk, = (module / "build/outputs/apk" / variant).glob("*.apk")
        paths[name] = apk
    cmd = ["pwsh", "-NoProfile", "-File", ROOT / "packaging/check.ps1",
           "-Distribution", "-ApkPath", paths["headset"], "-InputApkPath", paths["input"]]
    if android_only:
        cmd.append("-AndroidOnly")
    subprocess.run(cmd, check=True)
    code, _ = check_pair(paths, debug=variant == "debug", version=version)
    if version:
        check_previous_release(version, code)
    return paths


def stage_apks(paths):
    dest = OUT / "unsigned"
    dest.mkdir(parents=True, exist_ok=False)
    for component, label in COMPONENTS.items():
        shutil.copyfile(paths[component], dest / f"PSVRP-{label}-unsigned.apk")
    return dest


def prepare(tag):
    version = check_tag(tag) if tag else None
    debug = checked_build("debug")
    release = checked_build("release", version)
    if tag:
        dest = stage_apks(release)
    else:
        dest = OUT / "preview"
        dest.mkdir(parents=True, exist_ok=False)
        shutil.copyfile(debug["headset"], dest / "PSVRP-Headset.apk")

    with zipfile.ZipFile(dest / "PSVRP-Windows-x64.zip", "x", zipfile.ZIP_DEFLATED) as archive:
        archive.write(ROOT / "LICENSE", "LICENSE")
        archive.writestr("THIRD-PARTY.txt", notices.render())
        for file in sorted((ROOT / "dist").rglob("*")):
            if file.is_file():
                archive.write(file, file.relative_to(ROOT / "dist"))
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


def sign_apks(src, output, version=None):
    expected = os.environ["APK_CERT_SHA256"].replace(":", "").strip().lower()
    if not re.fullmatch("[a-f0-9]{64}", expected):
        raise ValueError("Set the release certificate SHA-256 fingerprint")
    paths = {k: src / f"PSVRP-{v}-unsigned.apk" for k, v in COMPONENTS.items()}
    code, name = check_pair(paths, debug=False, version=version)
    if output.exists():
        raise FileExistsError(output)
    signed = {}
    with tempfile.TemporaryDirectory() as temp:
        key = Path(temp) / "release.p12"
        key.write_bytes(base64.b64decode(os.environ.pop("APK_KEYSTORE_BASE64"), validate=True))
        for component in ("input", "headset"):
            apk = paths[component]
            if component == "headset":
                apk = embed(apk, signed["input"], temp)
            signed[component] = Path(temp) / f"{component}.apk"
            signer("sign", "--ks", key, "--ks-key-alias", os.environ["APK_KEY_ALIAS"],
                   "--ks-pass", "env:APK_STORE_PASSWORD", "--key-pass", "env:APK_KEY_PASSWORD",
                   "--v4-signing-enabled", "false", "--out", signed[component], apk)
        if check_pair(signed, debug=False, version=name, fingerprint=expected) != (code, name):
            raise ValueError("Version changed during signing")
        output.parent.mkdir(parents=True, exist_ok=True)
        with signed["headset"].open("rb") as source, output.open("xb") as target:
            shutil.copyfileobj(source, target)
        print(f"Headset APK SHA-256 {hashlib.sha256(output.read_bytes()).hexdigest()}")


def verify_signing(src):
    # Exercise the exact release signer, including embedding. Keep no signed artifact.
    with tempfile.TemporaryDirectory() as temp:
        sign_apks(src, Path(temp) / "headset.apk")


def sign(tag):
    version = check_tag(tag)
    src, dest = OUT / "unsigned", OUT / "release"
    dest.mkdir(parents=True, exist_ok=False)
    sign_apks(src, dest / f"PSVRP-{version}-Headset.apk", version)
    shutil.copyfile(src / "PSVRP-Windows-x64.zip", dest / f"PSVRP-{version}-Windows-x64.zip")
    checksums(dest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("prepare").add_argument("--tag")
    commands.add_parser("sign").add_argument("--tag", required=True)
    commands.add_parser("stage-apks")
    commands.add_parser("verify-signing")
    args = parser.parse_args()
    if args.command == "stage-apks":
        stage_apks(checked_build("release", android_only=True))
    elif args.command == "verify-signing":
        verify_signing(OUT / "unsigned")
    else:
        (prepare if args.command == "prepare" else sign)(args.tag)
