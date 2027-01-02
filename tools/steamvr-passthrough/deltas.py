"""Build the reversible session manifest from a verified pair of local shader sets."""

import argparse
import base64
import difflib
import hashlib
import json
from pathlib import Path


def sha(data):
    return hashlib.sha256(data).hexdigest()


def edits(before, after):
    # DXBC is word aligned. Each triple skips unchanged bytes then replaces
    # old with new (or new with old for recovery after an interrupted session).
    def words(data):
        return [data[i:i + 4] for i in range(0, len(data), 4)]

    def encode(data):
        return base64.b64encode(data).decode("ascii")

    cursor = 0
    for tag, i, j, k, end in difflib.SequenceMatcher(
            None, words(before), words(after), autojunk=False).get_opcodes():
        if tag != "equal":
            yield [4 * (i - cursor), encode(before[4*i:4*j]), encode(after[4*k:4*end])]
            cursor = j


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("originals", type=Path, help="directory with exactly the 12 original files")
    parser.add_argument("patched", type=Path, help="directory with tested shaders")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    paths = sorted(args.originals.glob("distort*.fxo"))
    if len(paths) != 12:
        parser.error("expected 12 original shaders")
    patches = []
    for path in paths:
        before = path.read_bytes()
        after = (args.patched / path.name).read_bytes()
        if before == after or not all(d.startswith(b"DXBC") for d in (before, after)):
            parser.error(f"invalid shader pair for {path.name}")
        patches.append(dict(name=path.name, stock=sha(before), patched=sha(after),
                            edits=list(edits(before, after))))
    args.output.write_text(json.dumps(patches, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
