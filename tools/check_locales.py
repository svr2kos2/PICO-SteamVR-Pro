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

# Check layout inflation references and local resource names without requiring a device.
res = android / "src/main/res"
layouts = "\n".join(path.read_text() for path in (res / "layout").glob("*.xml"))
activity = next((android / "src/main/kotlin").rglob("MainActivity.kt")).read_text()
used_ids = set(re.findall(r"R\.id\.(\w+)", activity))
declared = set(re.findall(r"@\+id/(\w+)", layouts))
assert used_ids <= declared, used_ids - declared
strings = {node.attrib["name"] for node in ET.parse(res / "values/strings.xml").getroot()}
references = set(re.findall(r"@string/(\w+)", layouts))
for source in (android / "src/main/kotlin").rglob("*.kt"):
    references.update(re.findall(r"(?<!android\.)R\.string\.(\w+)", source.read_text()))
assert references <= strings, references - strings
for name in re.findall(r"@drawable/(\w+)", layouts):
    ET.parse(res / f"drawable/{name}.xml")
print(len(used_ids), "launcher view IDs and", len(references), "string references resolved")
