#!/usr/bin/env python3
"""Check format and access rules against a running Jellyfin server. Read-only apart from signing in and out.
Needs JF_URL, JF_ADMIN_USER, JF_ADMIN_PW in the environment."""
import json, os, urllib.request as u, urllib.error
B = os.environ["JF_URL"].rstrip("/")
ID = 'MediaBrowser Client="spec-check", Device="spec-check", DeviceId="spec-check-1", Version="1"'
class NoRedir(u.HTTPRedirectHandler):
    def redirect_request(self, *a): return None
op = u.build_opener(NoRedir)
def rq(path, method="GET", tok=None, body=None, hdr=None, rng=None):
    h = dict(hdr) if hdr is not None else {"Authorization": ID + (f', Token="{tok}"' if tok else "")}
    if body is not None: h["Content-Type"] = "application/json"
    if rng: h["Range"] = rng
    try: r = op.open(u.Request(B + path, method=method, headers=h, data=None if body is None else json.dumps(body).encode()), timeout=60)
    except urllib.error.HTTPError as e: r = e
    return r.status, dict(r.headers), r.read(400000)
s, _, d = rq("/Users/AuthenticateByName", "POST", body={"Username": os.environ["JF_ADMIN_USER"], "Pw": os.environ["JF_ADMIN_PW"]})
assert s == 200, f"sign-in {s}"
J = json.loads(d); t = J["AccessToken"]; uid = J["User"]["Id"]
try:
    i = json.loads(rq("/Items?recursive=true&includeItemTypes=Movie&limit=1", tok=t)[2])["Items"][0]["Id"]
    dash = f"{i[:8]}-{i[8:12]}-{i[12:16]}-{i[16:20]}-{i[20:]}"
    def show(label, *a, **k):
        s, h, d = rq(*a, **k); ct = h.get("Content-Type", "")
        body = d[:90].decode(errors="replace") if "json" in ct or "text" in ct else f"{len(d)} bytes"
        print(f"{label:44} {s} {ct[:48]:48} {h.get('Content-Range','')} {h.get('Location','')} {body}")
    show("no sign-in: video file", f"/Videos/{i}/stream?static=true", hdr={}, rng="bytes=0-99")
    show("no sign-in: download", f"/Items/{i}/Download", hdr={}, rng="bytes=0-99")
    show("no sign-in: poster", f"/Items/{i}/Images/Primary?maxWidth=50", hdr={})
    show("no sign-in: HLS master", f"/Videos/{i}/master.m3u8?mediaSourceId={i}", hdr={})
    show("no sign-in: item", f"/Items/{i}", hdr={})
    show("no sign-in: public users", "/Users/Public", hdr={})
    show("path in mixed case", "/sYsTeM/iNfO/pUbLiC", hdr={})
    show("query names and enum in mixed case", "/Items?RECURSIVE=true&LIMIT=1&includeitemtypes=movie&fields=", tok=t)
    show("camelCase profile", "/System/Info/Public", hdr={"Accept": 'application/json; profile="CamelCase"'})
    show("header X-Emby-Token", "/System/Info", hdr={"X-Emby-Token": t})
    show("query api_key", "/System/Info?api_key=" + t, hdr={})
    show("query ApiKey", "/System/Info?ApiKey=" + t, hdr={})
    show("unknown name in list", "/Items?includeItemTypes=Movie,Nonsense&recursive=true&limit=1", tok=t)
    show("malformed id", "/Items/not-a-guid", tok=t)
    show("unknown id", "/Items/11111111111111111111111111111111", tok=t)
    show("id with dashes", f"/Items/{dash}", tok=t)
    show("malformed number", "/Items?limit=abc", tok=t)
    show("hidden Users/{id}/Items", f"/Users/{uid}/Items?limit=1", tok=t)
    show("prefix /emby", "/emby/System/Info/Public", hdr={})
    show("prefix /mediabrowser", "/mediabrowser/System/Info/Public", hdr={})
    show("/health", "/health", hdr={}); show("/", "/", hdr={}); show("/metrics", "/metrics", hdr={})
    x = json.loads(rq("/Items?recursive=true", tok=t)[2]); print("Items without limit: returned", len(x["Items"]), "of", x["TotalRecordCount"])
    x = json.loads(rq(f"/Items/{i}", tok=t)[2]); print("dates", x.get("DateCreated"), x.get("PremiereDate"), "| nulls sent:", sum(v is None for v in x.values()), "| keys", len(x))
finally:
    print("signed out", rq("/Sessions/Logout", "POST", tok=t)[0])
