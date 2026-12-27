#!/usr/bin/env python3
"""Turn spec/openapi.json and the source facts into `se batch` lines. usage: make_batch.py <jellyfin source> <jellyfin.db> <out dir>"""
import json, re, sys, sqlite3, pathlib
src, db, out = pathlib.Path(sys.argv[1]), sys.argv[2], pathlib.Path(sys.argv[3]); out.mkdir(exist_ok=True)
q = lambda s: '"' + re.sub(r"\s+", " ", str(s)).replace("\\", "/").replace('"', "'").strip() + '"'
def row(kind, **f): return kind + " " + " ".join(f"{k}={q(v)}" for k, v in f.items() if v not in (None, "")) + " source=discovered"
slug = lambda s: re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")
A = []
A += [row("ROL", name="Administrator", description="Holds every right."), row("ROL", name="User", description="A signed-in person; some rights are switched on per user."),
      row("ROL", name="API key", description="A program signing in with a key. Treated as an administrator; not a person."),
      row("ROL", name="First-time setup", description="Anyone, but only until the setup wizard is finished."), row("ROL", name="Local network", description="A request from the server's own network, signed in or not.")]
A += [row("SYS", name="HTTP API", type="api-service", purpose="Answers clients over HTTP, and streams media to them."), row("SYS", name="Live socket", type="api-service", purpose="Keeps an open connection to each client for remote control, live updates and SyncPlay."),
      row("SYS", name="Jellyfin web", type="external", purpose="The existing web client (also shown inside the Android app)."), row("SYS", name="Jellyfin Android", type="external", purpose="The existing Android client: native player and downloads, web client for the rest.")]
adm, usr, key = "ROL-administrator", "ROL-user", "ROL-api-key"
PR = {"DefaultAuthorization": ([adm, usr, key], "Any signed-in user, inside their allowed hours, and from outside the home network only if remote access is on."),
 "RequiresElevation": ([adm, key], "Administrators and API keys."), "FirstTimeSetupOrElevated": ([adm, key, "ROL-first-time-setup"], "Administrators; anyone until setup is finished."),
 "FirstTimeSetupOrDefault": ([adm, usr, key, "ROL-first-time-setup"], "Signed-in users; anyone until setup is finished."),
 "FirstTimeSetupOrIgnoreParentalControl": ([adm, usr, key, "ROL-first-time-setup"], "As above, even outside a user's allowed hours."), "IgnoreParentalControl": ([adm, usr, key], "Signed-in users, even outside their allowed hours."),
 "LocalAccessOrRequiresElevation": ([adm, key, "ROL-local-network"], "Administrators, or any request from the local network without signing in."), "Download": ([adm, usr, key], "Users with EnableContentDownloading."),
 "CollectionManagement": ([adm, usr, key], "Users with EnableCollectionManagement."), "LiveTvAccess": ([adm, usr, key], "Users with EnableLiveTvAccess."), "LiveTvManagement": ([adm, usr, key], "Users with EnableLiveTvManagement."),
 "SubtitleManagement": ([adm, usr, key], "Users with EnableSubtitleManagement."), "LyricManagement": ([adm, usr, key], "Users with EnableLyricManagement."),
 "SyncPlayHasAccess": ([adm, usr], "Users whose SyncPlay access is not None."), "SyncPlayCreateGroup": ([adm, usr], "Users allowed to create SyncPlay groups."),
 "SyncPlayJoinGroup": ([adm, usr], "Users allowed to join SyncPlay groups."), "SyncPlayIsInGroup": ([adm, usr], "Users currently in a SyncPlay group.")}
A += [row("PRM", name=n, roles=",".join(r), notes=t) for n, (r, t) in PR.items()]
A += [row("INTF", name="Jellyfin HTTP API", provider="SYS-http-api", style="request-response", about="Field-level definitions: spec/openapi.json"),
      row("INTF", name="Live socket messages", provider="SYS-live-socket", style="stream", about="WebSocket at /socket (any path is accepted). JSON objects: MessageType, MessageId (server to client only), Data."),
      row("INTF", name="Network discovery", provider="SYS-http-api", style="stream", about="UDP port 7359, broadcast.")]
(out / "1-base.txt").write_text("\n".join(A) + "\n")

# endpoints
d = json.load(open("spec/openapi.json")); M = ("get", "post", "put", "delete", "patch"); S = d["components"]["schemas"]
def ty(s):
    if not s: return "file or text"
    if "$ref" in s: return s["$ref"].rsplit("/", 1)[1]
    for k in ("allOf", "oneOf", "anyOf"):
        if k in s: return "|".join(ty(x) for x in s[k])
    t = s.get("type"); t = "/".join(t) if isinstance(t, list) else t
    if t and "array" in t: return ty(s.get("items")) + "[]"
    return {"uuid": "id", "date-time": "datetime", "int64": "int64", "int32": "int", "double": "number", "float": "number"}.get(s.get("format"), t or "any")
def content(r):
    c = r.get("content") or {}; types = [k for k in c if "profile=" not in k]; sch = next((x["schema"] for x in c.values() if x.get("schema")), None)
    return " ".join(x for x in (ty(sch) if sch else "", f"({', '.join(types)})" if types else "") if x)
def is_list(o):
    r = next((r for c, r in o["responses"].items() if c == "200"), {}); s = next((x["schema"] for x in (r.get("content") or {}).values() if x.get("schema")), {})
    p = S.get(s.get("$ref", "").rsplit("/", 1)[-1], {}).get("properties", {}); return s.get("type") == "array" or {"Items", "TotalRecordCount"} <= set(p)
def kind(m, o):
    n = o.get("operationId", "")
    if m == "get": return "list" if is_list(o) else "get"
    if m == "delete": return "delete"
    if re.match(r"(Create|Add|Upload|New)", n): return "create"
    if re.match(r"(Update|Set|Post.*Image|Rename|Move|Mark|Unmark)", n): return "update"
    return "action"
B = []; seen = []
for p, v in d["paths"].items():
    for m in M:
        o = v.get(m)
        if not o: continue
        sec = (o.get("security") or [{}])[0].get("CustomAuthentication") if o.get("security") else None
        named = [x for x in sec or [] if x != "DefaultAuthorization"]
        pol = named[0] if named else ("DefaultAuthorization" if sec is not None else None)
        params = {}
        for x in o.get("parameters", []):
            params.setdefault(x["in"], []).append(x["name"] + ("*" if x.get("required") and x["in"] != "path" else "") + ":" + ty(x["schema"]) + (f" (split on {x['x-delimiter']})" if x.get("x-delimiter") else ""))
        body = o.get("requestBody"); req = "; ".join(f"{w}: {', '.join(n)}" for w, n in params.items())
        if body: req += ("; " if req else "") + "body: " + (content(body) or "raw")
        good = "; ".join(f"{c} {content(r)}".strip() for c, r in o["responses"].items() if c[0] in "23"); bad = "; ".join(f"{c} {r.get('description','')}".strip() for c, r in o["responses"].items() if c[0] in "45")
        names = {x["name"].lower() for x in o.get("parameters", [])}; k = kind(m, o)
        same = [w for w, y in d["paths"].items() if re.sub(r"\{\w+\}", "{}", w).lower() == re.sub(r"\{\w+\}", "{}", p).lower()]
        head = any("head" in d["paths"][w] for w in same)
        notes = [f"group={o['tags'][0]}", f"origin={o['x-origin']}", f"in 12.4={'yes' if o.get('x-in-12.4') else 'no'}", f"in 13={'yes' if o.get('x-in-13') else 'no'}", f"used by={'+'.join(o['x-used-by']) or 'neither app checked'}"]
        if len(named) > 1: notes.append("also needs " + ", ".join(named[1:]))
        if head: notes.append("also answers HEAD")
        if o.get("deprecated"): notes.append("deprecated")
        if o.get("x-same-as"): notes.append("same as " + o["x-same-as"])
        if o.get("x-note"): notes.append(o["x-note"])
        if o.get("x-source"): notes.append(o["x-source"])
        B.append(row("API", method=m.upper(), path=p, summary=o.get("summary") or o.get("operationId"), op=k, is_public="yes" if pol is None else "no", permission=f"PRM-{pol.lower()}" if pol else None,
                     paginated=("yes" if {"startindex", "limit"} <= names else "no") if k == "list" else None, request=req or "nothing", response=good or "not described", errors=bad, system="SYS-http-api", notes="; ".join(notes)))
for m, p, t, r, pub in (("GET", "/", "Send the browser to the web client.", "302 to web/", 1), ("GET", "/web/{path}", "Serve the web client's files.", "200 file; index.html is sent with Cache-Control: no-cache", 1),
    ("GET", "/robots.txt", "Send crawlers to the web client's robots file.", "302 to web/robots.txt", 1), ("GET", "/health", "Say whether the server is healthy.", "200 text: Healthy", 1),
    ("GET", "/metrics", "Give monitoring figures. Only when metrics are switched on; 404 otherwise.", "200 Prometheus text", 1), ("GET", "/api-docs/openapi.json", "Give the API description.", "200 OpenAPI JSON", 1),
    ("GET", "/socket", "Open the live socket (WebSocket upgrade). The current server accepts the upgrade at any address.", "101 switching protocols", 0)):
    B.append(row("API", method=m, path=p, summary=t, op="action" if p == "/socket" else "get", is_public="yes" if pub else "no", permission=None if pub else "PRM-defaultauthorization", request="nothing" if pub else "sign-in header, or query: ApiKey", response=r, errors=None if pub else "403 when not signed in (checked live)", system="SYS-live-socket" if p == "/socket" else "SYS-http-api", notes="group=Outside the API code; origin=server start-up"))
(out / "2-api.txt").write_text("\n".join(B) + "\n")

# live messages
C = []; en = (src / "MediaBrowser.Model/Session/SessionMessageType.cs").read_text(); inbound = False; done = set()
data = {}
for f in (src / "MediaBrowser.Controller/Net/WebSocketMessages").glob("*bound/*.cs"):
    t = f.read_text(); mt = re.search(r"SessionMessageType\.(\w+)", t); g = re.search(r"class \w+\s*:\s*\w+?WebSocketMessage(?:<(.+)>)?\s*$", t, re.M)
    if mt: data[(f.parent.name, mt[1])] = g[1] if g and g[1] else None
def msg(direction, n):
    g = data.get((direction, n)); note = "Data: " + (g or "none")
    if direction == "Inbound" and n.endswith("Start"): note = "Data: 'initial delay ms,interval ms' as one text, for example '0,1500'"
    if n == "ForceKeepAlive": note = "Data: 60, the seconds after which a silent connection is dropped"
    if n == "SyncPlayGroupUpdate": note = "Data: one of the SyncPlay group updates: GroupJoined, GroupLeft, UserJoined, UserLeft, StateUpdate, PlayQueue, NotInGroup, GroupDoesNotExist, LibraryAccessDenied"
    C.append(row("MSG", name=n + (" (from client)" if direction == "Inbound" else ""), interface="INTF-live-socket-messages", payload=note, about="client to server" if direction == "Inbound" else "server to client"))
sect = "Outbound"
for line in en.splitlines():
    if "Client -> Server" in line: sect = "Inbound"
    if "// Shared" in line: sect = "both"
    if x := re.match(r"\s+(\w+),", line):
        for s in (("Inbound", "Outbound") if sect == "both" else (sect,)): msg(s, x[1])
C += [row("MSG", name="Discovery question", interface="INTF-network-discovery", payload="UTF-8 text containing 'who is JellyfinServer?', any case", about="client broadcast to UDP 7359"),
      row("MSG", name="Discovery answer", interface="INTF-network-discovery", payload="JSON: Address, Id, Name, EndpointAddress", about="server to the asking address")]
(out / "3-messages.txt").write_text("\n".join(C) + "\n")

# stored data
PUR = dict(AccessSchedules="Hours in which a user may watch.", ActivityLogs="What happened on the server, for administrators.", AncestorIds="Which folders and series an item sits under.", ApiKeys="Keys that programs sign in with.", AttachmentStreamInfos="Files attached inside a video, such as fonts.",
 BaseItemImageInfos="Pictures belonging to an item.", BaseItemMetadataFields="Fields of an item locked against automatic updates.", BaseItemProviders="An item's ids at outside databases such as TMDb.", BaseItemTrailerTypes="Kinds of trailer an item is.", BaseItems="Everything in the library: films, series, seasons, episodes, music, books, photos, folders, collections, playlists.",
 Chapters="Chapter marks in a video.", CustomItemDisplayPreferences="Extra display settings a client keeps per item.", DeviceOptions="A custom name for a device.", Devices="Signed-in devices and their tokens.", DisplayPreferences="A user's display settings per client.", HomeSection="The order of rows on a user's home page.",
 ImageInfos="A user's profile picture.", ItemDisplayPreferences="How a user views and sorts one library.", ItemValues="Distinct genres, studios, tags and artists.", ItemValuesMap="Which items have which genre, studio, tag or artist.", KeyframeData="Keyframe positions, used to cut streams.", LinkedChildren="Items inside playlists, collections and linked versions.",
 MediaSegments="Intro, outro, recap and similar ranges.", MediaStreamInfos="Video, audio and subtitle tracks in a file.", PeopleBaseItemMap="Who did what in an item.", Peoples="Actors, directors and other people.", Permissions="Rights switched on or off per user.", Preferences="Per-user lists, such as blocked tags and allowed folders.",
 TrickplayInfos="Preview thumbnail sheets for seeking.", UserData="A user's progress, watched state, favourites and ratings.", Users="People who sign in.")
c = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
ref = {t: dict(purpose=why, columns=[dict(name=x[1], type=x[2], required=bool(x[3]), key=bool(x[5])) for x in c.execute(f'pragma table_info("{t}")')],
               links=[dict(column=f[3], table=f[2], on_delete=f[6]) for f in c.execute(f'pragma foreign_key_list("{t}")')]) for t, why in PUR.items()}
json.dump(ref, open("source/existing-database.json", "w"), indent=1)
print(dict(base=len(A), api=len(B), messages=len(C), tables_for_reference=len(ref)))
