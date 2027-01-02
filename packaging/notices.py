"""Make the Windows notice from the exact locked dependency graphs used by CI."""
from collections import defaultdict
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-pc-windows-msvc"


def dependencies():
    for manifest in (ROOT / "Cargo.toml", ROOT / "pc/panel/src-tauri/Cargo.toml"):
        data = json.loads(subprocess.check_output([
            "cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET,
            "--manifest-path", manifest,
        ]))
        for pkg in data["packages"]:
            if pkg["source"]:
                yield pkg


def render():
    output = [
        "PSVRP Windows — third-party software",
        "Sources and build instructions: https://github.com/svr2kos2/PICO-SteamVR-Pro",
        "OpenVR, AMF and NVENC notices are in the driver directories.",
        (ROOT / "pc/panel/FRONTEND-NOTICES.txt").read_text(encoding="utf-8"),
        "OpenXR headers 1.1.53 — The Khronos Group Inc. (Apache-2.0)",
        "Rust dependencies (including build tools)",
    ]
    texts = defaultdict(list)
    packages = {(p["name"], p["version"]): p for p in dependencies()}
    for (name, version), pkg in sorted(packages.items()):
        folder = Path(pkg["manifest_path"]).parent
        label = f"{name} {version}"
        output.append(f"{label} | {pkg['license'] or 'see license file'} | https://crates.io/crates/{name}/{version}")
        paths = [p for p in folder.iterdir() if p.name.upper().startswith(
            ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT"))]
        if pkg["license_file"]:
            paths.append(folder / pkg["license_file"])
        if name == "libusb1-sys":
            paths.append(folder / "libusb/COPYING")
            output.append(
                "Bundled libusb (LGPL-2.1-or-later) is linked statically into psvrp-core.exe.\n"
                "The bundled C sources are in libusb/ in the corresponding crate archive:\n"
                f"https://static.crates.io/crates/{name}/{name}-{version}.crate\n"
                "To relink, extract the PSVRP source for this release and the above crate, modify "
                "libusb as needed, and add the local crate under [patch.crates-io] in the root Cargo.toml. "
                "Follow docs/build.md to build psvrp-core with cargo build -p psvrp-core --release. "
                "You may modify and reverse engineer the application to debug modifications to libusb."
            )
        for path in sorted(set(paths)):
            if path.is_file():
                text = path.read_text(encoding="utf-8", errors="replace").strip()
                if text and label not in texts[text]:
                    texts[text].append(label)
    if not any(name == "libusb1-sys" for name, _ in packages):
        raise ValueError("Check USB license inventory")
    for text, labels in texts.items():
        output.extend(["\n" + "=" * 64, ", ".join(labels), text])
    return "\n".join(output) + "\n"


if __name__ == "__main__":
    print(render())
