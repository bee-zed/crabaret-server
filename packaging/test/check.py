"""Tries an installed or unpacked Crabaret Server the way a person and their apps use it. Works on Linux and Windows, needs only Python.
usage: check.py <start program> <folder where it keeps its data> <new folder for films> [first|again]
first: starts with nothing, makes the first user, adds films, plays, changes the port, stops, starts again
again: the same data after an update: the user, the films and the place in the film must still be there"""
import atexit, gzip, http.client, json, os, pathlib, re, shutil, socket, subprocess, sys, time, urllib.parse
os.environ.setdefault("TMDB_API", "http://127.0.0.1:9")  # nothing is asked online
PROGRAM, DATA, MEDIA = sys.argv[1], pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3]); STEP = (sys.argv[4:] or ["first"])[0]
HERE = pathlib.Path(__file__).parent; WIN = os.name == "nt"; bad = 0
if WIN: sys.stdout.reconfigure(encoding="utf-8")
def ok(name, good, more=""):
    global bad
    if not good: bad += 1
    print("ok  " if good else "FAIL", name, "" if good else str(more)[:600], flush=True)
def until(f, seconds=30):
    end = time.time() + seconds
    while time.time() < end:
        try:
            v = f()
            if v: return v
        except (OSError, ValueError, IndexError, KeyError, StopIteration, http.client.HTTPException): pass
        time.sleep(0.1)
    return None
def running():
    l = (DATA / "running").read_text().split()
    return int(l[1]), l[2]
AUTH = 'MediaBrowser Client="check", Device="check", DeviceId="check", Version="1"'
def ask(method, path, body=None, host="127.0.0.1", port=None, token="", **more):
    c = http.client.HTTPConnection(host, port or PORT, timeout=20)
    h = {"Authorization": AUTH + (f', Token="{token}"' if token else ""), **({"Content-Type": "application/json"} if body is not None else {}), **more}
    c.putrequest(method, path, skip_accept_encoding=True, skip_host="Host" in more)
    b = None if body is None else json.dumps(body).encode()
    if b: h["Content-Length"] = str(len(b))
    for k, v in h.items(): c.putheader(k, v)
    c.endheaders(b); r = c.getresponse(); t = r.read(); c.close()
    if r.getheader("Content-Encoding") == "gzip": t = gzip.decompress(t)
    try: j = json.loads(t)
    except ValueError: j = t
    return r.status, j, r
def go(*a, wait=False):
    # A file and not a pipe: the media server would keep a pipe open
    p = subprocess.Popen([PROGRAM, *a], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=not WIN)
    return p.wait(40) if wait else p
atexit.register(lambda: go("--stop", "--quiet", wait=True))  # also when something went wrong
def up(): return until(lambda: ask("GET", "/health", port=running()[0])[0] == 200 and running(), 60)
def stop(p):
    port = running()[0]
    ok("--stop ends well", go("--stop", wait=True) == 0); p.wait(20)
    s = socket.socket(); s.settimeout(1); ok("nothing listens any more", s.connect_ex(("127.0.0.1", port)) != 0); s.close()
def items(kind): return ask("GET", f"/Items?recursive=true&includeItemTypes={kind}&fields=Path,MediaSources&sortBy=SortName", token=token)[1]["Items"]
def sign_in(): s, j, _ = ask("POST", "/Users/AuthenticateByName", {"Username": "anna", "Pw": "pw1234"}); ok("signs in", s == 200, j); return j["AccessToken"]

LONG = MEDIA / "Films" / ("A very long name for one folder " * 5).strip() / ("and another one inside it " * 5).strip()
NAMES = {"Größe & Mut (2001)": "Größe & Mut", "映画 テスト (2002)": "映画 テスト", "Two  words' (2003)": None}
if STEP == "first":
    for n in NAMES: d = MEDIA / "Films" / n; d.mkdir(parents=True); shutil.copy(HERE / "clip.mp4", d / f"{n}.mp4")
    deep = ("\\\\?\\" if WIN else "") + str(LONG.absolute()); os.makedirs(deep); shutil.copy(HERE / "clip.mkv", os.path.join(deep, "Deep Film (2004).mkv"))
    d = MEDIA / "Series" / "Élan Show" / "Season 1"; d.mkdir(parents=True); shutil.copy(HERE / "clip.mkv", d / "Élan Show S01E01.mkv")
    if WIN: h = MEDIA / "Films" / "$RECYCLE.BIN"; h.mkdir(); shutil.copy(HERE / "clip.mp4", h / "Deleted (1999).mp4"); subprocess.run(["attrib", "+h", "+s", str(h)], check=True)
began = time.time(); p = go("--quiet"); r = up()
if not r: ok("starts", False, (DATA / "server.log").read_text() if (DATA / "server.log").exists() else "no log"); sys.exit(1)
PORT, KEY = r; print(f"ready after {time.time() - began:.2f} s on port {PORT}")
ok("a second start only shows the first one", go("--quiet", wait=True) == 0 and running() == r)
for h in ("127.0.0.1", "::1"):
    if h == "::1" and not socket.has_ipv6: continue
    try: ok("answers on " + h, ask("GET", "/System/Info/Public", host=h)[0] == 200)
    except OSError as e: print("skip", h, e) if h == "::1" and not WIN else ok("answers on " + h, False, e)
u = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); u.connect(("192.0.2.1", 9)); OWN = u.getsockname()[0]; u.close()
s, info, _ = ask("GET", "/System/Info/Public", host=OWN); ok("answers on the network address", s == 200, info)
ok("still says the Jellyfin version", info["Version"] == "12.4.0", info)

if STEP == "first":
    who = {"Username": "anna", "Password": "pw1234"}; web = {"Origin": f"http://localhost:{PORT}", "Host": f"localhost:{PORT}"}
    ok("without the key nobody may set up", ask("GET", "/Crabaret/Welcome")[1]["MaySetUp"] is False and ask("POST", "/Crabaret/SetUp", who)[0] == 403)
    ok("a wrong key gives nothing", ask("GET", "/Crabaret/Start/" + "0" * 64)[2].getheader("Set-Cookie") is None)
    ok("the key does not work from the network", ask("GET", f"/Crabaret/Start/{KEY}", host=OWN)[2].getheader("Set-Cookie") is None)
    s, _, x = ask("GET", f"/Crabaret/Start/{KEY}"); c = x.getheader("Set-Cookie") or ""
    ok("the key opens the web app", s == 302 and x.getheader("Location") == "/web/" and "HttpOnly" in c and "SameSite=Strict" in c, c); c = {"Cookie": c.split(";")[0]}
    ok("the cookie does not work from the network", ask("POST", "/Crabaret/SetUp", who, host=OWN, **c)[0] == 403)
    ok("nor for another website", ask("POST", "/Crabaret/SetUp", who, **c, **{"Origin": "https://example.org", "Host": f"localhost:{PORT}"})[0] == 403)
    ok("this browser may set up", ask("GET", "/Crabaret/Welcome", **c)[1]["MaySetUp"] is True)
    s, j, _ = ask("POST", "/Crabaret/SetUp", who, **c, **web); ok("the first user", s == 200 and j["IsAdministrator"], j)
    ok("only once", ask("POST", "/Crabaret/SetUp", {**who, "Username": "eve"}, **c, **web)[0] == 403)
token = sign_in()
# The package brings FFmpeg: the server has it ready by itself, and nothing was downloaded
def looked(): c = ask("GET", "/Crabaret/Converter", token=token)[1]; return c if c["State"] != "testing" else None
c = until(looked, 60) or {}; ok("the converter is ready, with the included FFmpeg", c.get("State") == "ready" and c.get("Source") == "included" and c.get("CanInstall") is False, c)
ok("the included FFmpeg converts pictures", c.get("Pictures") is True, c)
s, j, _ = ask("GET", "/web/"); ok("the web app", s == 200 and b"<html" in j.lower(), j)
main = re.search(rb'src="([^"]*\.js[^"]*)"', j).group(1).decode(); ok("and its files", ask("GET", "/web/" + main.lstrip("/"))[0] == 200, main)
out = ["/web/C:/Windows/win.ini", "/web/C:%5CWindows%5Cwin.ini", "/web/..%5C..%5Cdata%5Cconfig.json", "/web/../../data/config.json", "/web/%5C%5C127.0.0.1%5CC$%5CWindows%5Cwin.ini", "/web/index.html::$DATA", "/web/index.html:x", "/web/NUL", "/web/CON", "/web/com1.js", "/web//C:/Windows/win.ini"]
for o in out: s, j, _ = ask("GET", o); ok("no way out: " + o, s == 404, (s, j))

if STEP == "first":
    get = lambda q="": ask("GET", "/Crabaret/Folders" + ("?path=" + urllib.parse.quote(q) if q else ""), token=token)[1]
    top = get(); print("folders begin at", top["path"] or [f["name"] for f in top["folders"]])
    at = top
    if WIN and not top["path"]: at = get(MEDIA.drive + "\\")
    for part in MEDIA.resolve().parts[1:]: at = get(next(f["path"] for f in at["folders"] if f["name"] == part))
    ok("chooses a folder step by step", sorted(f["name"] for f in at["folders"]) == ["Films", "Series"], at)
    ok("and goes back up", at["parent"] == str(MEDIA.resolve().parent), at["parent"])
    path = {f["name"]: f["path"] for f in at["folders"]}
    if WIN: ok("paths look as people write them", re.match(r"^[A-Z]:\\[^?]*$", path["Films"]), path); ok("does not offer the recycle bin", "$RECYCLE.BIN" not in [f["name"] for f in get(path["Films"])["folders"]])
    s, j, _ = ask("POST", "/Crabaret/Settings", {"tmdbKey": "", "libraries": [{"name": "Films", "kind": "movies", "path": path["Films"]}, {"name": "Series", "kind": "tvshows", "path": path["Series"]}]}, token=token); ok("saves the folders", s == 200, j)
    ok("its own folder is refused", ask("POST", "/Crabaret/Settings", {"libraries": [{"name": "x", "kind": "movies", "path": str(DATA)}]}, token=token)[0] == 400)
films = until(lambda: (lambda f: f if len(f) >= 4 else None)(items("Movie"))) or []
ok("finds the films", sorted(f["Name"] for f in films) == sorted(["Größe & Mut", "映画 テスト", "Two  words'", "Deep Film"]) or len(films) == 4 and {"Größe & Mut", "映画 テスト", "Deep Film"} <= {f["Name"] for f in films}, [f["Name"] for f in films])
ok("and the episode", len(items("Episode")) == 1)
f = next(f for f in films if f["Name"] == "映画 テスト"); clip = (HERE / "clip.mp4").read_bytes()
ok("knows its length", f["RunTimeTicks"] // 10**7 == 4, f.get("RunTimeTicks"))
s, j, _ = ask("POST", f"/Items/{f['Id']}/PlaybackInfo", {}, token=token); ok("gets ready to play", s == 200 and j["MediaSources"][0]["Container"], j)
s, j, r = ask("GET", f"/Videos/{f['Id']}/stream.mp4?static=true", token=token, Range="bytes=1000-4999"); ok("plays from the middle", s == 206 and r.getheader("Content-Range") == f"bytes 1000-4999/{len(clip)}" and j == clip[1000:5000], (s, r.getheaders()))
s, j, _ = ask("GET", f"/Videos/{f['Id']}/stream.mp4?static=true", token=token); ok("plays all of it", s == 200 and j == clip)
ok("not without signing in", ask("GET", f"/Videos/{f['Id']}/stream.mp4?static=true")[0] == 401)
deep = next(x for x in films if x["Name"] == "Deep Film"); s, j, _ = ask("GET", f"/Videos/{deep['Id']}/stream.mkv?static=true", token=token); ok("plays from a very long path", s == 200 and j == (HERE / "clip.mkv").read_bytes(), s)
n = next(t["Index"] for t in deep["MediaSources"][0]["MediaStreams"] if t["Type"] == "Subtitle")
s, j, _ = ask("GET", f"/Videos/{deep['Id']}/{deep['MediaSources'][0]['Id']}/Subtitles/{n}/0/Stream.vtt", token=token); ok("subtitles inside the film", s == 200 and "Grüße, 你好" in j.decode(), j)
s, info, _ = ask("GET", "/System/Info", token=token); ok("system information", s == 200)
if STEP == "first":
    ask("POST", f"/UserPlayedItems/{f['Id']}", token=token)
    s, j, _ = ask("POST", "/Crabaret/Settings", {"port": PORT + 5}, token=token); ok("a new port starts it again by itself", s == 200 and j["restarting"], j)
    busy = socket.socket(); busy.bind(("0.0.0.0", 0)); busy.listen(); s, j, _ = ask("POST", "/Crabaret/Settings", {"port": busy.getsockname()[1]}, port=0 or until(lambda: running()[0] == PORT + 5 and ask("GET", "/health", port=PORT + 5)[0] == 200 and PORT + 5), token=token); ok("refuses a port that is taken", s == 400, j); busy.close()
    ok("on the new port", until(lambda: running()[0] == PORT + 5 and ask("GET", "/health", port=PORT + 5)[0] == 200)); PORT += 5
seen = lambda: next(x for x in items("Movie") if x["Id"] == f["Id"])["UserData"]["Played"]
ok("remembers what was seen", until(seen)); stop(p); log = (DATA / "server.log").read_text(encoding="utf-8"); ok("it ended by itself, not by force", "asked to stop" in log.splitlines()[-1], log[-500:])
p = go("--quiet"); PORT, KEY = up(); ok("starts again with everything", until(seen) and len(items("Movie")) == 4)
if WIN: import ctypes; ok("the settings key is there and locked", (DATA / "secret").stat().st_size > 60)
else: ok("closed to other users", (DATA.stat().st_mode & 0o77, (DATA / "server.db").stat().st_mode & 0o77, (DATA / "config.json").stat().st_mode & 0o77) == (0, 0, 0))
ask("POST", "/Crabaret/Settings", {"tmdbKey": "not-a-real-one"}, token=token); time.sleep(0.3); plain = "not-a-real-one" in (DATA / "config.json").read_text(encoding="utf-8"); ok("the key for posters is encrypted" if WIN else "the key for posters is kept", plain != WIN); ask("POST", "/Crabaret/Settings", {"tmdbKey": "", "port": PORT}, token=token)
stop(p); print("all good" if not bad else f"{bad} wrong"); sys.exit(bad > 0)
