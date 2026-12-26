#!/usr/bin/env python3
"""Lists interface strings that Resources/ru.lproj doesn't translate, and translations nothing uses.

Needs a build that saved them: TALKY_BUILD_SETTINGS="SWIFT_EMIT_LOC_STRINGS=YES" scripts/app.sh Trial
"""
import json, pathlib, re, sys

root = pathlib.Path(__file__).parent.parent
used = set()
for file in (root / "build/trial").rglob("*.stringsdata"):
    data = json.loads(file.read_text())
    source = pathlib.Path(data["source"])
    if root / "Sources" in source.parents and source.exists():
        used |= {entry["key"] for table in data["tables"].values() for entry in table}
# These reach Text as variables, out of the compiler's sight.
used |= set(re.findall(r'detail: "([^"]+)"', (root / "Sources/SpeechEngine/ModelStore.swift").read_text()))
file = root / "Resources/ru.lproj/Localizable.strings"
text = file.read_text() if file.exists() else ""
known = {re.sub(r'\\(.)', r'\1', key) for key in re.findall(r'^"((?:[^"\\]|\\.)*)" = ', text, re.M)}
for key in sorted(used - known): print("missing:", json.dumps(key, ensure_ascii=False))
for key in sorted(known - used): print("unused: ", json.dumps(key, ensure_ascii=False))
sys.exit(used != known)
