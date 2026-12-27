#!/usr/bin/env python3
"""Lists the interface's strings that have no translation, and translations nothing uses.

Any text in the code that looks like words counts, so a few lines are false alarms; `// not words` at a line's end hides them.
"""
import pathlib
import re

root = pathlib.Path(__file__).resolve().parent.parent / "crates"
table = (root / "app/assets/strings/ru.strings").read_text()
known = {k.replace('\\"', '"') for k in re.findall(r'^"((?:[^"\\]|\\.)*)"\s*=', table, re.M)}
used = set()
for path in sorted([*(root / "app/src").rglob("*.rs"), root / "engine/src/store.rs"]):
    if path.name in ("trial.rs", "words.rs"):
        continue
    code = path.read_text().split("#[cfg(test)]\nmod tests")[0]
    for line in code.splitlines():
        if line.lstrip().startswith("//") or line.endswith("// not words"):
            continue
        for text in re.findall(r'(?<![br#\w])"((?:[^"\\]|\\.)*)"', line):
            text = text.replace('\\"', '"')
            used.add(text)
            looks = re.match(r"^[A-Z%“ ·].*", text) and re.search(r"[a-z]{2}", text) and not re.match(r"^[A-Z]\w*[A-Z.\d]\w*$", text)
            if looks and text not in known:
                print(f"{path.relative_to(root)}: {text}")
print("\nNot used:", *sorted(known - used), sep="\n  ")
