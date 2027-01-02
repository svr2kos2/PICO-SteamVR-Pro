"""Generate the two tested D3D11 shaders from a local SteamVR installation."""

import argparse
import hashlib
from pathlib import Path
import struct
import subprocess
from tempfile import TemporaryDirectory


def verify(data, expected, name):
    actual = hashlib.sha256(data).hexdigest()
    if actual != expected:
        raise SystemExit(f"Unsupported {name} (SHA-256 {actual})")
    return data


def instructions(data):
    # Both original shaders and both helpers have the same five DXBC chunks.
    chunks = struct.unpack_from("<5I", data, 32)
    start = chunks[3] + 8
    count = struct.unpack_from("<I", data, start + 4)[0]
    words = struct.unpack_from(f"<{count}I", data, start)
    ops = []
    i = 2
    while i < count:
        size = (words[i] >> 24) & 127
        if not size or i + size > count:
            raise ValueError("Invalid shader instruction")
        ops.append(words[i:i + size])
        i += size
    return chunks, ops


def compile_helper(fxc, name, expected):
    source = Path(__file__).with_name(name)
    with TemporaryDirectory() as tmp:
        output = Path(tmp) / "helper.fxo"
        subprocess.run([fxc, "/nologo", "/T", "ps_5_0", "/E", "main",
                        "/Fo", output, source], check=True)
        data = verify(output.read_bytes(), expected, name)
        return instructions(data)[1]


def assemble(data, chunks, ops, stats, checksum):
    _, signature, _, code, old_stats = chunks
    stream = b"".join(struct.pack(f"<{len(op)}I", *op) for op in ops)
    result = bytearray(data[:code + 16] + stream + data[old_stats:])
    new_stats = code + 16 + len(stream)

    def put(offset, value):
        struct.pack_into("<I", result, offset, value)

    put(24, len(result))
    put(48, new_stats)
    put(code + 4, len(stream) + 8)
    put(code + 12, len(stream) // 4 + 2)
    put(signature + 8 + 28, 0x30f)  # Read SV_Position.xy
    for index, delta in stats.items():
        offset = new_stats + 8 + 4 * index
        put(offset, struct.unpack_from("<I", result, offset)[0] + delta)
    # Fixed DXBC header for this exact output. Verify the entire file below.
    result[4:20] = bytes.fromhex(checksum)
    return result


def sky(data, fxc):
    verify(data, "56d8787e316cf3c3bc07ad7da657b13cad0e12006cfdd919a92f04829ce43238",
           "distort_geom_ps.fxo")
    chunks, ops = instructions(data)
    marker = compile_helper(fxc, "marker.hlsl",
                            "88f4fdfda2baf604f38fc85654c6ce486c18c081619fe0437b81f7d06200fac7")
    # Save the shaded pixel in r4. Redirect the helper's TEXCOORD0 to r4
    # and leave the result in r0 for SteamVR's edge fade and output.
    ops[6] = (0x2000068, 5)  # dcl_temps
    extra = [(0x5000036, 0x1000f2, 4, 0x100e46, 0)]
    for op in marker[6:-2]:
        words = list(op)
        for i in range(1, len(words) - 1):
            if words[i] in (0x10103a, 0x101246) and words[i + 1] == 1:
                words[i] -= 0x1000
                words[i + 1] = 4
        extra.append(words)
    ops[28:28] = extra
    ops.insert(4, marker[2])  # dcl_input_ps_siv position
    stats = {0: len(extra), 1: 1, 3: 1, 4: 38, 6: 37, 7: 1, 8: 1, 19: 13, 20: 2, 21: 4}
    result = assemble(data, chunks, ops, stats, "43b988fcb187c1f1673930c29caa4d2f")
    return verify(result, "a9ec505a4acf7020aced77e4680cebf94c65fa846e552e661655f888c35f5bb2",
                  "sky output")


def grid(data, fxc):
    verify(data, "6d98df168706a8b894511c6d814e54735276eef08b73087cef01bc26af296081",
           "distort_geom_grid_ps.fxo")
    chunks, ops = instructions(data)
    mask = compile_helper(fxc, "grid-mask.hlsl",
                          "1f2a00c0fdca485bf9e041799748d7ad0e03e6f17601fa4aa3afcee649a12417")
    # Save saturate(weight * 4/3) in r1.x, evaluate the mask in r0 and
    # select zero or r1.x before the original premultiplied output.
    extra = [(0x7002038, 0x100012, 1, 0x10000a, 0, 0x4001, 0x3faaaaab),
             *mask[5:10],
             (0x9000037, 0x100012, 0, 0x10000a, 0, 0x4001, 0, 0x10000a, 1)]
    ops[88:88] = extra
    ops.insert(2, mask[1])
    stats = {0: len(extra), 3: 1, 4: 1, 5: 1, 6: 2, 20: 1, 21: 1}
    result = assemble(data, chunks, ops, stats, "9cf9dd918f6f6c8d4af8a688c414f255")
    return verify(result, "97e1190594f30d323d0e97d9cd790b90f34bbe69accf73655971e61533fdaf7f",
                  "grid output")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("steamvr", type=Path, help="original SteamVR directory")
    parser.add_argument("output", type=Path, help="new directory for generated files")
    parser.add_argument("--fxc", default="fxc.exe")
    args = parser.parse_args()
    verify((args.steamvr / "bin/win64/vrcompositor.exe").read_bytes(),
           "98b4e16db76da25f1b2e0a63fbeac81f90ac9500f34e22f1b1b8dca414c763d9", "vrcompositor")
    source = args.steamvr / "resources/shaders/d3d11"
    outputs = {name: build((source / name).read_bytes(), args.fxc)
               for name, build in [("distort_geom_ps.fxo", sky), ("distort_geom_grid_ps.fxo", grid)]}
    args.output.mkdir(parents=True, exist_ok=False)
    for name, data in outputs.items():
        (args.output / name).write_bytes(data)


if __name__ == "__main__":
    main()
