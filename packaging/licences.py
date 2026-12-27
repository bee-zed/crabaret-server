"""Writes the licences of everything in the programs into one file, as they ask.
usage: licences.py <target>[,<target>] <output> [package]     package: only what is in this one, such as media-server; otherwise all programs"""
import html, json, pathlib, re, subprocess, sys
targets, output, only = sys.argv[1].split(","), pathlib.Path(sys.argv[2]), sys.argv[3] if len(sys.argv) > 3 else None
NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")
parts, texts, without = {}, {}, []
def text(t, name): texts.setdefault(t.strip().replace("\r\n", "\n"), []).append(name)
for target in targets:
    m = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target], capture_output=True, check=True).stdout)
    packages, nodes, used = {p["id"]: p for p in m["packages"]}, {n["id"]: n for n in m["resolve"]["nodes"]}, set()
    todo = [i for i in m["workspace_members"] if only in (None, packages[i]["name"])]
    if not todo: sys.exit(f"no package {only}")
    while todo:
        i = todo.pop()
        if i in used: continue
        used.add(i); todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    parts.update({(p["name"], p["version"]): p for p in (packages[i] for i in used) if p["source"]})
lines = []
for (name, version), p in sorted(parts.items()):
    lines.append(f"{name} {version}: {p['license']}, {p['repository'] or ''}")
    folder = pathlib.Path(p["manifest_path"]).parent
    # Also in folders below: some libraries contain others
    files = [f for f in sorted(folder.rglob("*")) if f.is_file() and f.name.upper().startswith(NAMES) and f.suffix.lower() in ("", ".txt", ".md", ".mit", ".apache") and not {"tests", "benches", "sqlcipher"} & set(f.relative_to(folder).parts)]
    if not files: without.append(name)
    for f in files: text(f.read_text("utf-8", "replace"), name)
if any(n == "libsqlite3-sys" for n, _ in parts): lines.append("SQLite: in the public domain, https://www.sqlite.org/copyright.html")
root = pathlib.Path(subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True).stdout.strip())
lines.append("The Rust standard library: MIT OR Apache-2.0, https://github.com/rust-lang/rust")
std = root / "share/doc/rust/COPYRIGHT-library.html"
if std.exists():
    # It repeats the same texts for each of its parts; here each is there once
    page, plain, name = std.read_text("utf-8"), lambda h: html.unescape(re.sub(r"<[^>]+>", "", h)), "the Rust standard library"
    text(re.sub(r"\s*\n\s*\n\s*", "\n\n", plain(re.sub(r"<style.*?</style>|<title>.*?</title>|<details>.*?</details>|<ul>.*?</ul>", "", page, flags=re.S))), name)
    for t in re.findall(r"<pre>(.*?)</pre>", page, re.S): text(plain(t), name)
else: without.append("the Rust standard library")
if any("android" in t for t in targets):
    lines.append("Inter, the typeface: SIL Open Font License 1.1, https://github.com/rsms/inter")
    text((pathlib.Path(__file__).parent / "INTER-LICENSE.txt").read_text("utf-8"), "Inter")
if without: print("no licence text found for:", ", ".join(without), file=sys.stderr)
out = ["This program contains the parts below. Each is under its own licence. The texts follow after the list.\nSource code of the whole: https://github.com/bee-zed/crabaret\n"] + lines
for t, names in texts.items(): out.append(f"\n{'=' * 80}\n{', '.join(dict.fromkeys(names))}\n{'=' * 80}\n{t}")
output.write_text("\n".join(out) + "\n", "utf-8")
