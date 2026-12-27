#!/usr/bin/env python3
"""Which operations do jellyfin-web and jellyfin-android call? Static reading, so a lower bound with some name-based guesses.

usage: client_usage.py <jellyfin-web> <jellyfin-android> <routes.json> > source/client-usage.json
"""
import json, re, sys, glob, pathlib
web, droid, routes = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), json.load(open(sys.argv[3]))
norm = lambda p: re.sub(r"\{[^}]*\}", "{}", p).lower().strip("/")
known = {(r["method"], norm(r["path"])): r for r in routes}
def text(root, exts, skip=("node_modules", "/dist/", ".test.")):
    return {str(f.relative_to(root)): f.read_text(errors="ignore") for e in exts for f in root.rglob("*." + e) if not any(s in str(f) for s in skip)}
use, unknown = {}, set()
def hit(client, method, path, how):
    k = (method, norm(path))
    if k in known: use.setdefault(f"{method} {known[k]['path']}", {}).setdefault(client, set()).add(how)
    else: unknown.add(f"{client} {method} {path} ({how})")
# 1. web, TypeScript SDK: function name -> method + path, then calls on that name
W = text(web / "src", ("ts", "tsx", "js", "jsx"))
WT = "\n".join(W.values())
for f in glob.glob(str(web / "node_modules/@jellyfin/sdk/lib/generated-client/api/*-api.js")):
    s = open(f).read()
    for m in re.finditer(r"^        (\w+): async \([^\n]*\n\s*(?:.*\n){0,40}?\s*const localVarPath = `([^`]*)`(?:.*\n){0,12}?.*method: '(\w+)'", s, re.M):
        if re.search(r"\.\s*" + m[1] + r"\s*\(", WT): hit("web", m[3], m[2], "sdk " + m[1])
# 2. web, older api client: method body -> getUrl + type
src = "\n".join(json.load(open(web / "node_modules/jellyfin-apiclient/dist/jellyfin-apiclient.js.map")).get("sourcesContent") or [])
for m in re.finditer(r"^    (?:async )?(\w+)\(([^)]*)\) \{\n(.*?)^    \}", src, re.M | re.S):
    if not re.search(r"\.\s*" + m[1] + r"\s*\(", WT): continue
    for g in re.finditer(r"getUrl\(\s*[`'\"]([^`'\"]+)", m[3]):
        ty = re.search(r"type:\s*['\"](\w+)", m[3])
        hit("web", (ty[1] if ty else "GET").upper(), re.sub(r"\$\{[^}]*\}", "{}", g[1]).split("?")[0], "apiclient " + m[1])
# 3. web, direct getUrl in the app
for m in re.finditer(r"getUrl\(\s*[`'\"]([^`'\"]+)['\"`]", WT):
    near = WT[max(0, m.start() - 200):m.end() + 200]; ty = re.search(r"type:\s*['\"](\w+)", near)
    hit("web", (ty[1] if ty else "GET").upper(), re.sub(r"\$\{[^}]*\}", "{}", m[1]).split("?")[0], "direct")
# 4. android native code: Kotlin SDK method names follow the operation names
A = "\n".join(text(droid, ("kt",), ("/build/", "/test/")).values())
for r in routes:
    n = r["action"][0].lower() + r["action"][1:]
    for c in (n, n + "Url"):
        if re.search(r"[aA]pi\s*\.\s*" + c + r"\s*\(", A): hit("android", r["method"], r["path"], "sdk " + c)
json.dump({"used": {k: {c: sorted(h) for c, h in v.items()} for k, v in sorted(use.items())}, "unmatched": sorted(unknown)}, sys.stdout, indent=1)
