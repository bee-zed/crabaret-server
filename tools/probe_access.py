#!/usr/bin/env python3
"""Can an ordinary user read another user's data, and what is open without signing in? Reads only.
Needs JF_URL, JF_ADMIN_USER/PW, JF_VIEWER_USER/PW."""
import json, os, urllib.request as u, urllib.error
B = os.environ["JF_URL"].rstrip("/"); H = 'MediaBrowser Client="spec-check", Device="spec-check", DeviceId="spec-check-%s", Version="1"'
def rq(path, tok=None, who="x", body=None, method="GET", anon=False):
    h = {} if anon else {"Authorization": H % who + (f', Token="{tok}"' if tok else "")}
    if body is not None: h["Content-Type"] = "application/json"
    try: r = u.urlopen(u.Request(B + path, method=method, headers=h, data=json.dumps(body).encode() if body is not None else None), timeout=30)
    except urllib.error.HTTPError as e: r = e
    return r.status, r.read(300000)
def login(w):
    s, d = rq("/Users/AuthenticateByName", who=w, body={"Username": os.environ[f"JF_{w}_USER"], "Pw": os.environ[f"JF_{w}_PW"]}, method="POST"); assert s == 200, (w, s)
    j = json.loads(d); return j["AccessToken"], j["User"]["Id"]
at, aid = login("ADMIN"); vt, vid = login("VIEWER")
try:
    items = json.loads(rq("/Items?recursive=true&includeItemTypes=Movie,Episode&fields=MediaSources&limit=100", at, "ADMIN")[1])["Items"]; i = items[0]["Id"]
    print("signed in as the ordinary user, asking with the administrator's userId:")
    for p in (f"/Users/{aid}", f"/Items?userId={aid}&limit=1", f"/Users/{aid}/Items?limit=1", f"/Items/{i}?userId={aid}", f"/Items/{i}/ThemeMedia?userId={aid}", f"/UserViews?userId={aid}", f"/UserItems/Resume?userId={aid}",
              f"/UserItems/{i}/UserData?userId={aid}", f"/Items/Latest?userId={aid}", f"/Shows/NextUp?userId={aid}", f"/DisplayPreferences/usersettings?userId={aid}&client=emby", f"/Persons?userId={aid}&limit=1", f"/Search/Hints?searchTerm=a&userId={aid}", f"/Genres?userId={aid}", f"/Channels?userId={aid}", f"/Items/Suggestions?userId={aid}", f"/Items/Filters?userId={aid}"):
        print(" ", rq(p, vt, "VIEWER")[0], p.replace(aid, "{admin}").replace(i, "{item}"))
    print("not signed in:"); sub = att = None
    for it in items:
        for ms in it.get("MediaSources", []):
            for st in ms.get("MediaStreams", []):
                if st["Type"] == "Subtitle" and st.get("IsTextSubtitleStream"): sub = sub or f"/Videos/{it['Id']}/{ms['Id']}/Subtitles/{st['Index']}/Stream.vtt"
            for a in ms.get("MediaAttachments", []): att = att or f"/Videos/{it['Id']}/{ms['Id']}/Attachments/{a['Index']}"
    print("  subtitle", rq(sub, anon=True)[0] if sub else "none on this server"); print("  attachment", rq(att, anon=True)[0] if att else "none on this server")
finally: print("signed out", rq("/Sessions/Logout", at, "ADMIN", method="POST")[0], rq("/Sessions/Logout", vt, "VIEWER", method="POST")[0])
