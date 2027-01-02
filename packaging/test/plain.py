"""Tries a server that something else starts, such as a container: first user, a folder, a film, stop, start again. Needs only Python.
usage: plain.py <port> <folder for films here> <the same folder as the server sees it> <command: add a user> <command: start> <command: stop>
The password arrives on the first command's input. The second one may end at once or run as long as the server."""
import json, os, pathlib, shutil, subprocess, sys, time, urllib.parse, urllib.request, urllib.error
PORT, HERE, THERE, ADD, START, STOP = sys.argv[1:7]; HERE = pathlib.Path(HERE); bad = 0; token = ""
def ok(name, good, more=""):
    global bad
    bad += not good; print("ok  " if good else "FAIL", name, "" if good else str(more)[:500], flush=True)
def ask(path, body=None, **head):
    auth = 'MediaBrowser Client="plain", Device="plain", DeviceId="plain", Version="1"' + (f', Token="{token}"' if token else "")
    r = urllib.request.Request(f"http://127.0.0.1:{PORT}{path}", None if body is None else json.dumps(body).encode(), {"Authorization": auth, "Content-Type": "application/json", **head})
    try:
        with urllib.request.urlopen(r, timeout=15) as a: s, b = a.status, a.read()
    except urllib.error.HTTPError as e: s, b = e.code, e.read()
    try: return s, json.loads(b)
    except ValueError: return s, b
def until(f, seconds=60):
    end = time.time() + seconds
    while time.time() < end:
        try:
            if v := f(): return v
        except (OSError, KeyError, IndexError, TypeError): pass
        time.sleep(0.2)
def films(): return ask("/Items?recursive=true&includeItemTypes=Movie&fields=MediaSources")[1]["Items"]
def start():
    p = subprocess.Popen(START, shell=True, stdin=subprocess.DEVNULL); t = time.time(); r = until(lambda: ask("/health")[0] == 200); ok("answers", r); print(f"ready after {time.time() - t:.1f} s", flush=True)
    if not r: subprocess.run(STOP, shell=True); sys.exit(1)
    return p
def stop(p):
    s = subprocess.run(STOP, shell=True, stdout=subprocess.DEVNULL).returncode; p.wait(30)
    def quiet():
        try: ask("/health"); return False
        except OSError: return True
    ok("stops", s == 0 and until(quiet, 20), s)
def sign_in():
    global token
    token = ""; s, j = ask("/Users/AuthenticateByName", {"Username": "anna", "Pw": "pw1234"}); ok("signs in", s == 200, j); token = j["AccessToken"]
def converter():
    # The package brings FFmpeg: the server has it ready by itself, and nothing was downloaded
    def looked():
        c = ask("/Crabaret/Converter")[1]
        return c if c["State"] != "testing" else None
    c = until(looked) or {}; ok("the converter is ready, with the included FFmpeg", c.get("State") == "ready" and c.get("Source") == "included" and c.get("CanInstall") is False, c)
    ok("the included FFmpeg converts pictures", c.get("Pictures") is True, c)
clip = pathlib.Path(__file__).parent / "clip.mp4"; d = HERE / "Films" / "Größe 映画 (2001)"; d.mkdir(parents=True); shutil.copy(clip, d / "Größe 映画 (2001).mp4")
r = subprocess.run(ADD, shell=True, input=b"pw1234\n", timeout=60); ok("the first user", r.returncode == 0)
p = start(); sign_in(); converter(); s, j = ask("/Crabaret/Settings", {"libraries": [{"name": "Films", "kind": "movies", "path": f"{THERE}/Films"}]}); ok("adds a folder", s == 200, j)
f = until(lambda: films()[0]); ok("finds the film", f and f["Name"] == "Größe 映画", f)
def plays():
    u = f"/Videos/{f['Id']}/stream.mp4?static=true&api_key={urllib.parse.quote(token)}"; whole = clip.read_bytes()
    s, b = ask(u, Range="bytes=1000-1999"); ok("plays from the middle", s == 206 and b == whole[1000:2000], (s, b[:100])); s, b = ask(u); ok("plays all of it", s == 200 and b == whole, s)
plays(); s, b = ask("/web/"); ok("the web app", s == 200, s); ok("marks it as seen", ask(f"/UserPlayedItems/{f['Id']}", {})[0] == 200); print("version", ask("/Crabaret/Version")[1], flush=True)
stop(p); p = start(); sign_in(); g = until(lambda: films()[0]); ok("after a new start the film is there, and seen", g and g["Id"] == f["Id"] and g["UserData"]["Played"], g); plays(); stop(p)
print("all good" if not bad else f"{bad} wrong"); sys.exit(bool(bad))
