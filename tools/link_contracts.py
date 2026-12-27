#!/usr/bin/env python3
"""List every operation on its interface and record which ones each existing app uses."""
import subprocess, json, re
def rows(k):
    t = subprocess.run(["se", "sql", f"select * from k_{k}"], capture_output=True, text=True); return t.stdout
ids = lambda k: re.findall(rf"^({k}-\S+)", subprocess.run(["se", "list", k, "--limit", "5000"], capture_output=True, text=True).stdout, re.M)
snap = {}
subprocess.run(["se", "export"], capture_output=True)
for l in open(".se/snapshot.jsonl"):
    try: o = json.loads(l)
    except ValueError: continue
    s = json.dumps(o)
    if m := re.search(r'"(API-[^"]+)"', s): snap.setdefault(m[1], s)
api, msg = ids("API"), ids("MSG")
use = {c: [a for a in api if re.search(rf"used by=[a-z+]*{c}", snap.get(a, ""))] for c in ("web", "android")}
print(len(api), len(msg), {c: len(v) for c, v in use.items()})
S = lambda *a: print(subprocess.run(["se", *a], capture_output=True, text=True).stdout.strip()[:160] or "?")
S("set", "INTF-jellyfin-http-api", "operations=" + ",".join(a for a in api if a != "API-get-socket"))
S("set", "INTF-live-socket-messages", "operations=" + ",".join(m for m in msg if "discovery" not in m))
S("set", "INTF-network-discovery", "operations=" + ",".join(m for m in msg if "discovery" in m))
for c, n in (("web", "SYS-jellyfin-web"), ("android", "SYS-jellyfin-android")):
    S("add", "CTR", "interface=INTF-jellyfin-http-api", f"consumer={n}", "operations=" + ",".join(use[c]), "provider_obligations=Answers these operations as the spec describes, with the same field names and formats.",
      "consumer_obligations=Signs in with the Authorization header, or ApiKey where a header cannot be set.", "terms=Found by reading the app's code by function name: may include a few it no longer calls, and miss addresses built at run time.", "source=discovered")
