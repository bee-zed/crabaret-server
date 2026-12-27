#!/usr/bin/env python3
"""Compare the server source, spec/openapi.json and the se rows, both ways. Exit 1 on any difference. usage: verify.py <jellyfin source>"""
import json, re, sys, subprocess, pathlib
src = pathlib.Path(sys.argv[1]); M = ("get", "post", "put", "delete", "patch", "head"); n = lambda p: re.sub(r"\{\w+\}", "{}", p).lower().rstrip("/") or "/"
fresh = json.loads(subprocess.run([sys.executable, "tools/extract_routes.py", str(src)], capture_output=True, text=True, check=True).stdout)
F = {(r["method"], n(r["path"])) for r in fresh}; G = {(r["method"], n(r["path"])) for r in json.load(open("source/routes-12.4.json"))}
D = json.load(open("spec/openapi.json"))["paths"]; O = {(m.upper(), n(p)) for p, v in D.items() for m in v if m in M}
only12 = {(m.upper(), n(p)) for p, v in D.items() for m, o in v.items() if m in M and not o["x-in-13"]}
st = json.load(open("source/jellyfin-openapi-12.4.json"))["paths"]; T = {(m.upper(), n(p)) for p, v in st.items() for m in v if m in M}
import sqlite3
db = sqlite3.connect(f"file:{next(pathlib.Path('.se').glob('*.db'))}?mode=ro", uri=True)
E = {(m, n(p)) for m, p in db.execute("select method, path from k_api")}
start = {("GET", x) for x in ("/", "/web/{}", "/robots.txt", "/health", "/metrics", "/api-docs/openapi.json", "/socket")}
attr = sum(len(re.findall(r"^\s*\[Http(?:Get|Post|Put|Delete|Head|Patch)", f.read_text(), re.M)) for f in list((src / "Jellyfin.Api/Controllers").glob("*.cs")) + [src / "MediaBrowser.Providers/Plugins/Tmdb/Api/TmdbController.cs"])
en = re.findall(r"^\s+(\w+),", (src / "MediaBrowser.Model/Session/SessionMessageType.cs").read_text(), re.M)
ms = subprocess.run(["se", "list", "MSG", "--limit", "999"], capture_output=True, text=True).stdout
bad = 0
def chk(t, diff, size):
    global bad; bad += bool(diff); print(f"{'ok  ' if not diff else 'DIFF'} {t}: {size}", sorted(diff)[:8] if diff else "")
chk("route attributes in source = routes extracted", {(attr, len(fresh))} if attr != len(fresh) else set(), attr)
chk("source routes missing from openapi.json", F - O, len(F)); chk("12.4 source routes missing from openapi.json", G - O, len(G)); chk("12.4 operations missing from openapi.json", T - O, len(T)); chk("openapi.json operations with no origin in source or 12.4", (O - F - G) | (only12 - G), len(O))
nohead = {(m, p) for m, p in O if m != "HEAD"}; chk("operations missing from se (HEAD is folded into GET)", nohead - E, len(nohead)); chk("se endpoints not in openapi.json or server start-up", E - nohead - start, len(E))
chk("HEAD without a GET", {(m, p) for m, p in O if m == "HEAD" and ("GET", p) not in O}, sum(m == "HEAD" for m, _ in O))
chk("live message types missing from se", {x for x in en if not re.search(rf"\b{x}\b", ms, re.I)}, len(en))
sys.exit(bool(bad))
