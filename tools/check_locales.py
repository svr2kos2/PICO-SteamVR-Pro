"""Validate headset and accessibility companion text, including Android format arguments."""
from pathlib import Path
import re
import xml.etree.ElementTree as ET

android = Path(__file__).resolve().parents[1] / "android"


def signatures(path):
    keys = {}
    for node in ET.parse(path).getroot():
        if node.get("translatable") == "false":
            continue
        key = node.attrib["name"]
        assert key not in keys and node.text and node.text.strip(), (path, key)
        keys[key] = sorted(re.findall(r"%\d+\$[sd]", node.text))
    return keys


for module in [android, android / "input"]:
    res = module / "src/main/res"
    for layout in res.glob("layout/*.xml"):
        ET.parse(layout)
    default = signatures(res / "values/strings.xml")
    for lang in ["zh", "ko", "ja"]:
        path = res / f"values-{lang}/strings.xml"
        assert signatures(path) == default, path
    print(module.name, len(default), "messages × 4 locales")
