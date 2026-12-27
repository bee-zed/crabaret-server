#!/usr/bin/env python3
"""Does a server answer like another one? Starts a server program on films of its own, sends a fixed list of requests
(signed out, as a normal user, as an administrator) and writes down every answer, one line each.

usage: check-same.py <server program> <output file> [<work folder>]     needs ffmpeg; Linux; everything stays on 127.0.0.1

Run it with the program from before a change and with the one after it, then compare the two output files with `diff`.
Values that are new in every run (tokens, ids of users, dates of today, seals) are replaced by names such as <token1>.
The answers in full are in <output file>.bodies. The work folder is wiped at the start of every run, and must be the
same for the two runs that are compared, because the ids of films come from their paths."""
import base64, hashlib, http.client, json, os, pathlib, re, shutil, socket, subprocess, sys, time, urllib.parse

PROGRAM, OUT = os.path.abspath(sys.argv[1]), pathlib.Path(sys.argv[2]).resolve()
HOME = pathlib.Path(sys.argv[3] if len(sys.argv) > 3 else pathlib.Path.home() / ".local/share/crabaret-check-same").resolve()
HERE = pathlib.Path(__file__).resolve().parent.parent
PORT, MODULE = 8127, "module-token-0123456789"
NONE, BAD = "f" * 32, "not-an-id"
SCAN = "7738148ffcd07979c7ceb148e06b3aed"

lines, secrets, counts = [], {}, {}


def secret(kind, value):
    """Remembers a value that is different in every run"""
    if isinstance(value, str) and len(value) >= 8 and value not in secrets and value not in ("0" * 32,):
        counts[kind] = counts.get(kind, 0) + 1
        secrets[value] = f"<{kind}{counts[kind]}>"


def learn(v):
    if isinstance(v, list):
        for x in v:
            learn(x)
    elif isinstance(v, dict):
        for k, x in v.items():
            if k in ("AccessToken", "token"):
                secret("token", x)
            if k in ("ServerId", "server") and isinstance(x, str):
                secret("server", x)
            if k == "PlaySessionId":
                secret("ticket", x)
            if k in ("UserId", "LastUserId", "user"):
                secret("user", x)
            if k == "Id" and isinstance(x, str) and ("Policy" in v or "DeviceId" in v or "IsAdministrator" in v or "Email" in v):
                secret("who", x)
            if k == "id" and "username" in v:
                secret("who", x)
            learn(x)


def clean(text):
    for value, name in sorted(secrets.items(), key=lambda s: -len(s[0])):
        text = text.replace(value, name)
        if len(value) == 32:
            text = text.replace(f"{value[:8]}-{value[8:12]}-{value[12:16]}-{value[16:20]}-{value[20:]}", name)
    text = re.sub(r"20(2[5-9]|3\d)-\d\d-\d\d[T ]\d\d:\d\d:\d\d(\.\d+)?Z?", "<now>", text)
    text = re.sub(r"(Mon|Tue|Wed|Thu|Fri|Sat|Sun), \d\d \w{3} 20(2[5-9]|3\d) \d\d:\d\d:\d\d GMT", "<now>", text)
    # The seal on the address of a picture: made with a key of this data folder
    text = re.sub(r"\b([0-9a-f]{32})-[0-9a-f]{16,64}\b", r"\1-<seal>", text)
    # Made from the time a file was created, which nobody can set
    text = re.sub(r'"Etag": "[0-9a-f]+"', '"Etag": "<etag>"', text)
    # One entry for each minute in which there were requests: how many is chance
    text = re.sub(r'"minutes": \[[^\[\]]*\]', '"minutes": "<some>"', text)
    # Numbers that say how the computer is doing
    text = re.sub(r'"(FreeSpace|UsedSpace|memoryBytes|upSeconds|finishedAt|lastLogin|since|at|usedBytes)":\s*\d+', r'"\1":0', text)
    text = re.sub(r"\b\d+ ms\b", "<n> ms", text)
    # Scans and the online search run beside the requests: whether they have finished is chance
    text = re.sub(r'"running": (true|false)', '"running": "<either>"', text)
    text = re.sub(r'"details": (null|\{[^{}]*\})', '"details": "<either>"', text)
    # How long to wait after wrong passwords counts down while the requests are sent
    if "/Users/AuthenticateByName " in text and " -> 429 " in text:
        text = re.sub(r"retry-after: \d", "retry-after: <n>", text)
    text = re.sub(r"(sign in\. Try again in )\d seconds", r"\1<n> seconds", text)
    return text


class Server:
    def __init__(self, data, args=(), env=None):
        self.log = HOME / f"{data.name}.log"
        e = {**os.environ, "UPDATE_FILE": "http://127.0.0.1:9/", "TMDB_API": "http://127.0.0.1:9", "TMDB_PICTURES": "http://127.0.0.1:9",
             "MODULE_ROOTS": str(HOME / "media"), "MODULE_SECRET": "ab" * 32, "SET_UP_KEY": "k" * 40, "UPDATE_WAIT": "100000"}
        e.pop("MODULE_TOKEN", None)
        e.update(env or {})
        self.p = subprocess.Popen([PROGRAM, "--data", str(data), "--web", str(HOME / "web"), *args], env=e,
                                  stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=open(self.log, "ab"))
        for _ in range(200):
            time.sleep(0.05)
            if self.p.poll() is not None:
                sys.exit(f"the server ended: {self.log.read_text()}")
            try:
                if request("GET", "/health")[0] == 200:
                    break
            except OSError:
                pass
        self.scanned(data)

    def scanned(self, data, more=1):
        """Waits until the log says that a scan has finished (`more`: how many in all)"""
        config = json.loads((data / "config.json").read_text())
        for _ in range(400):
            if not config.get("libraries") or self.log.read_text().count("scan finished") >= more:
                break
            time.sleep(0.05)
        time.sleep(0.3)

    def stop(self):
        if self.p.poll() is None:
            self.p.terminate()
        out = self.p.communicate(timeout=20)[0].decode()
        lines.append((f"-- server ended with {self.p.returncode}; on standard output: {out!r}", None))


def request(method, path, body=None, headers=None):
    c = http.client.HTTPConnection("127.0.0.1", PORT, timeout=30)
    try:
        c.request(method, urllib.parse.quote(path, safe="/?&=%{}|,:;+-._~!*'()$@[]"), body=body, headers=headers or {})
        r = c.getresponse()
        return r.status, r.getheaders(), r.read()
    finally:
        c.close()


def auth(token=None, device="check"):
    a = f'MediaBrowser Client="check", Device="{device}", DeviceId="{device}", Version="1"'
    return a + (f', Token="{token}"' if token else "")


tokens = {"-": None}


def ask(who, method, path, body=None, headers=None, show=True, sort=False, numbers=False, note=""):
    """Sends one request and writes down the answer. `who`: "-" (nobody), "kid" or "boss"."""
    h = {"Authorization": auth(tokens[who], who)}
    if body is not None and not isinstance(body, bytes):
        body = json.dumps(body).encode()
        h["Content-Type"] = "application/json"
    h.update(headers or {})
    h = {k: v for k, v in h.items() if v is not None}
    status, got, data = request(method, path, body, h)
    kind = dict((k.lower(), v) for k, v in got).get("content-type", "")
    value = None
    if "json" in kind and data:
        try:
            value = json.loads(data)
            learn(value)
        except ValueError:
            pass
    # Tickets also stand in addresses: where a film in pieces is sent, and in lists
    for found in re.findall(r"(?:/pack/|/live/|PlaySessionId=)([0-9a-f]{32})", str(got) + data[:100_000].decode(errors="replace")):
        secret("ticket", found)
    if show:
        is_json = value is not None
        kept = sorted(f"{k.lower()}: {v}" for k, v in got if k.lower() != "date" and not (k.lower() == "content-length" and is_json))
        # Lists that have no fixed order
        if sort and isinstance(value, list):
            value.sort(key=lambda i: i.get("Name", i.get("username", "")))
        elif sort and value and "Items" in value:
            value["Items"].sort(key=lambda i: i["Id"])
        if is_json:
            text = json.dumps(value, ensure_ascii=False)
            if numbers:
                text = re.sub(r"(?<=: )-?\d+(\.\d+)?|(?<=[\[,] )-?\d+(?=[,\]])", "0", text)
        else:
            try:
                text = data.decode()
            except UnicodeDecodeError:
                text = f"<{len(data)} bytes, sha256 {hashlib.sha256(data).hexdigest()}>"
        lines.append((f"{who:4} {method:6} {path}{' ' + note if note else ''} -> {status} | {' | '.join(kept)}", text))
    return status, value if value is not None else data, dict((k.lower(), v) for k, v in got)


def everybody(method, path, body=None, **more):
    for who in ("-", "kid", "boss"):
        ask(who, method, path, body, **more)


def sign_in(who, password="pw1234"):
    s, j, _ = ask("-", "POST", "/Users/AuthenticateByName", {"Username": who, "Pw": password},
                  headers={"Authorization": auth(None, who)}, note=who)
    if s == 200:
        tokens[who] = j["AccessToken"]
        secret("who", j["User"]["Id"])
    return j


def films():
    """A small collection: films with details, pictures and subtitles beside them, a series, and a film in pieces"""
    media = HOME / "media"

    def ffmpeg(*args):
        subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-y", *map(str, args)], check=True)

    def put(path, content):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content if isinstance(content, bytes) else content.encode())

    def nfo(kind, title, extra=""):
        return (f"<{kind}><title>{title}</title><originaltitle>{title} original</originaltitle><plot>About {title}.</plot><tagline>A line</tagline>"
                "<genre>Drama</genre><genre>Short</genre><studio>Small Studio</studio><tag>blue</tag><mpaa>PG</mpaa><rating>7.5</rating>"
                "<criticrating>80</criticrating><premiered>2001-02-03</premiered><actor><name>Ana Actor</name><role>Self</role></actor>"
                f"<director>Dan Director</director><uniqueid type=\"imdb\">tt0123456</uniqueid>{extra}</{kind}>")

    clip, mkv = HERE / "packaging/test/clip.mp4", HERE / "packaging/test/clip.mkv"
    one = media / "Films" / "Clip One (2001)"
    one.mkdir(parents=True)
    shutil.copy(clip, one / "Clip One (2001).mp4")
    put(one / "movie.nfo", nfo("movie", "Clip One"))
    srt = "1\n00:00:00,100 --> 00:00:00,900\n<i>words</i>\n\n2\n00:00:01,000 --> 00:00:01,900\nmore words\n"
    put(one / "Clip One (2001).en.srt", srt)
    put(one / "Clip One (2001).de.forced.srt", srt)
    pic = HOME / "picture.jpg"
    ffmpeg("-f", "lavfi", "-i", "color=c=navy:s=64x96", "-frames:v", "1", "-fflags", "+bitexact", pic)
    for name in ("poster", "backdrop", "logo", "landscape"):
        shutil.copy(pic, one / f"{name}.jpg")
    two = media / "Films" / "Clip Two (2002)"
    two.mkdir()
    shutil.copy(mkv, two / "Clip Two (2002).mkv")
    put(two / "Clip Two (2002).nfo", "<movie><genre>Drama</genre><studio>Other Studio</studio><actor><name>Ana Actor</name></actor></movie>")
    # Two sounds and subtitles inside
    put(HOME / "inside.srt", srt)
    exact = ["-fflags", "+bitexact", "-flags:v", "+bitexact", "-flags:a", "+bitexact", "-map_metadata", "-1"]
    three = media / "Films" / "Many Tracks (2004)"
    three.mkdir()
    ffmpeg("-i", clip, "-f", "lavfi", "-i", "sine=f=500:d=2", "-i", HOME / "inside.srt", "-map", "0:v", "-map", "0:a?", "-map", "1:a", "-map", "2", "-c:v", "copy",
           "-c:a", "ac3", "-c:s", "srt", "-metadata:s:a:0", "language=eng", "-metadata:s:a:1", "language=fra", "-metadata:s:s:0", "language=eng",
           *exact, three / "Many Tracks (2004).mkv")
    pieces = media / "Films" / "Pieces (2003)"
    pieces.mkdir()
    ffmpeg("-i", clip, "-c", "copy", "-hls_time", "1", "-hls_list_size", "0", "-hls_playlist_type", "vod", *exact, pieces / "master.m3u8")
    show = media / "Shows" / "Show (2010)"
    for season, episode in ((1, 1), (1, 2), (1, 3), (2, 1), (2, 2)):
        d = show / f"Season {season}"
        d.mkdir(parents=True, exist_ok=True)
        shutil.copy(clip, d / f"Show S0{season}E0{episode}.mp4")
    put(show / "tvshow.nfo", nfo("tvshow", "Show"))
    shutil.copy(pic, show / "poster.jpg")
    shutil.copy(pic, show / "season01-poster.jpg")
    web = HOME / "web"
    put(web / "index.html", "<!doctype html><title>page</title>")
    put(web / "main.abc.chunk.js", "var a = 1;\n")
    put(web / "themes.css", "body {}\n")
    put(web / "only.js.gz", base64.b64decode("H4sIAAAAAAAC/0tPLEnMVbBVUCjPL8pJAQAAAP//AwBUpKsDDgAAAA=="))
    # The same times in every run: they are in the answers
    for root, dirs, files in os.walk(HOME):
        for name in dirs + files:
            os.utime(os.path.join(root, name), (1_577_836_800, 1_577_836_800))


def config(data, **more):
    data.mkdir(parents=True)
    libraries = [{"name": "Films", "kind": "movies", "path": str(HOME / "media/Films")},
                 {"name": "Shows", "kind": "tvshows", "path": str(HOME / "media/Shows")}]
    (data / "config.json").write_text(json.dumps({"port": PORT, "discovery": False, "serverName": "Same", "libraries": libraries, **more}))


def command(*args, stdin=b""):
    r = subprocess.run([PROGRAM, *args], input=stdin, capture_output=True, timeout=60)
    text = (r.stdout + b"|" + r.stderr).decode()
    text = re.sub(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d", "<now>", text)
    lines.append((f"-- media-server {' '.join(a for a in args if not a.startswith(str(HOME)))} -> {r.returncode}", text))


def profile(container="mp4,mkv", video="h264,hevc", sound="aac,ac3", transcode="h264", subtitles=("External", "vtt"), most=None):
    p = {"DirectPlayProfiles": [{"Type": "Video", "Container": container, "VideoCodec": video, "AudioCodec": sound}],
         "TranscodingProfiles": [{"Type": "Video", "Container": "mp4", "Protocol": "hls", "VideoCodec": transcode, "AudioCodec": "aac"}],
         "SubtitleProfiles": [{"Method": subtitles[0], "Format": subtitles[1]}]}
    if most:
        p["MaxStreamingBitrate"] = most
    return p


PROFILES = [
    ("plain", {}),
    ("direct", {"DeviceProfile": profile()}),
    ("embedded", {"DeviceProfile": profile(subtitles=("Embed", "srt"))}),
    ("no-mkv", {"DeviceProfile": profile(container="mp4")}),
    ("no-ac3", {"DeviceProfile": profile(sound="aac"), "AudioStreamIndex": 2}),
    ("second-sound", {"DeviceProfile": profile(), "AudioStreamIndex": 2, "SubtitleStreamIndex": 3}),
    ("narrow", {"DeviceProfile": profile(video="vp9", most=1000), "EnableDirectPlay": False, "EnableDirectStream": False}),
    ("nothing", {"DeviceProfile": profile(container="webm", video="vp9", sound="opus", transcode="vp9")}),
]


def browse(ids):
    """Every address that only reads"""
    every = [
        "/System/Info/Public", "/System/Ping", "/health", "/QuickConnect/Enabled", "/Users/Public", "/Branding/Configuration",
        "/Branding/Css", "/Branding/Css.css", "/Crabaret/Welcome", "/Crabaret/Version", "/Crabaret/Found/nothing",
        "/Users", "/Users/Me", f"/Users/{NONE}", f"/Users/{BAD}", "/Crabaret/Waiting", "/UserViews", "/UserViews/GroupingOptions",
        "/DisplayPreferences/usersettings?client=emby", "/Items", "/Items?recursive=true&sortBy=SortName",
        "/Items?recursive=true&sortBy=SortName&fields=Path,MediaSources,MediaStreams,People,Genres,Studios,Tags,Overview,ProviderIds,DateCreated,ParentId,ChildCount",
        "/Items?includeItemTypes=Audio", "/Items?recursive=true&searchTerm=clip", "/Items?recursive=true&genres=Drama&sortBy=DateCreated,SortName&sortOrder=Descending",
        "/Items?recursive=true&limit=2&startIndex=1&sortBy=SortName", "/Items?limit=x", "/Items?startIndex=x", "/Items?userId=me",
        f"/Items?userId={NONE}", f"/Items?userId={BAD}", "/Items/Counts", "/Items/Latest", "/Items/Latest?groupItems=false&limit=3",
        "/UserItems/Resume", "/UserItems/Resume?mediaTypes=Audio", "/Shows/NextUp", "/Shows/Upcoming", "/Items/Root",
        "/Items/Filters", "/Items/Filters2", "/Genres", "/Studios", "/Persons", "/Persons?personTypes=Director", "/Genres/drama",
        "/Studios/Small Studio", "/Persons/Ana Actor", "/Persons/Nobody", "/Search/Hints?searchTerm=clip", "/Search/Hints?searchTerm=show&limit=2",
        f"/Items/{NONE}", f"/Items/{BAD}", "/LiveTv/Info", "/LiveTv/Channels", "/Channels", "/Artists", "/MusicGenres", "/Trailers", "/Years",
        "/Auth/Keys", "/SyncPlay/List", "/Plugins", "/Packages", "/Repositories", "/Movies/Recommendations", "/System/Logs",
        "/web/ConfigurationPages", "/Auth/Providers", "/Auth/PasswordResetProviders", "/Sessions", "/Sessions?activeWithinSeconds=900",
        "/Sessions?deviceId=kid", "/System/Endpoint", "/System/Info", "/System/Info/Storage", "/System/ActivityLog/Entries?limit=3",
        "/System/ActivityLog/Entries?hasUserId=false&limit=3", "/System/Configuration", "/Library/VirtualFolders", "/Library/MediaFolders",
        "/ScheduledTasks", f"/ScheduledTasks/{SCAN}", "/Devices", "/Crabaret/Settings", "/Crabaret/Folders",
        f"/Crabaret/Folders?path={HOME / 'media'}", "/Crabaret/Folders?path=/nowhere", "/Crabaret/Update", "/Localization/Cultures",
        "/Localization/Options", "/Localization/Countries", "/Localization/ParentalRatings", "/Playback/BitrateTest",
        "/Playback/BitrateTest?size=70000", "/Playback/BitrateTest?size=x", "/no/such/address", f"/no/{ids['one']}/address",
        "/", "/web", "/web/", "/web/index.html", "/web/main.abc.chunk.js", "/web/themes.css", "/web/only.js", "/web/.hidden", "/web/none.js",
        "/socket", "/emby/System/Info/Public", "/mediabrowser/Items?recursive=true&sortBy=SortName", "/Users/{kid}/Views",
        "/Users/{kid}/Items?recursive=true&sortBy=SortName", "/Users/{kid}/Items/Resume", "/Users/{kid}/Items/Latest",
        f"/Users/{{kid}}/Items/{ids['one']}", "/Users/{boss}/Items", "/_module/health", "/_module/status",
    ]
    for path in every:
        for who in ("-", "kid", "boss"):
            # Devices used in the same instant have no fixed order
            ask(who, "GET", path.replace("{kid}", ids["kid"]).replace("{boss}", ids["boss"]), sort=path in ("/Devices", "/Users"))
    for who in ("kid", "boss"):
        ask(who, "GET", "/Items/Suggestions", sort=True)
    for name, item in ids["items"].items():
        for tail in ("", "/Ancestors", "/Similar", "/Images", "/Intros", "/InstantMix", "/SpecialFeatures", "/LocalTrailers", "/CriticReviews",
                     "/ThemeMedia", "/ThemeSongs", "/ThemeVideos", "/PlaybackInfo", "/ExternalIdInfos"):
            ask("kid", "GET", f"/Items/{item}{tail}", note=name)
        ask("boss", "GET", f"/Items/{item}/ExternalIdInfos", note=name)
        ask("boss", "GET", f"/Crabaret/Own/{item}", note=name)
        ask("kid", "GET", f"/UserItems/{item}/UserData", note=name)
    s, one = ids["series"], ids["one"]
    for path in (f"/Shows/{s}/Seasons", f"/Shows/{s}/Episodes", f"/Shows/{s}/Episodes?season=2", f"/Shows/{s}/Episodes?seasonId={ids['items']['season']}",
                 f"/Shows/{s}/Episodes?adjacentTo={ids['items']['episode']}", f"/Shows/{s}/Episodes?startItemId={ids['items']['episode']}",
                 f"/Shows/{s}/Episodes?isMissing=true", f"/Shows/{s}/Episodes?season=x", f"/Shows/{BAD}/Seasons", f"/Shows/{NONE}/Episodes",
                 f"/Movies/{one}/Similar", f"/Shows/{s}/Similar", f"/Videos/{one}/AdditionalParts", f"/MediaSegments/{one}",
                 f"/Items?parentId={s}&sortBy=SortName", f"/Items?ids={one},{s}"):
        ask("kid", "GET", path)


def files(ids):
    """Pictures, films and subtitles, with and without a sign-in"""
    items = ids["items"]
    for name in ("one", "series", "season"):
        item = items[name]
        for kind in ("Primary", "Backdrop", "Logo", "Thumb", "Banner"):
            everybody("GET", f"/Items/{item}/Images/{kind}")
        s, j, _ = ask("kid", "GET", f"/Items/{item}", show=False)
        tag = j.get("ImageTags", {}).get("Primary") if s == 200 else None
        if tag:
            for path in (f"/Items/{item}/Images/Primary?tag={tag}", f"/Items/{item}/Images/Primary/0?tag={tag}"):
                ask("-", "GET", path)
                ask("kid", "HEAD", path)
    for name in ("one", "two", "many"):
        item = items[name]
        for path in (f"/Videos/{item}/stream", f"/Videos/{item}/stream.mp4?static=true", f"/Items/{item}/Download", f"/Items/{item}/File"):
            everybody("GET", path)
        ask("kid", "HEAD", f"/Videos/{item}/stream")
        for wanted in ("bytes=1000-1999", "bytes=-500", "bytes=999999999-"):
            ask("kid", "GET", f"/Videos/{item}/stream", headers={"Range": wanted}, note=wanted)
        ask("-", "GET", f"/Videos/{item}/stream?api_key={tokens['kid']}")
    for name in ("one", "many"):
        item = items[name]
        for n in range(6):
            for tail in (f"{n}/Stream.vtt", f"{n}/0/Stream.srt"):
                ask("kid", "GET", f"/Videos/{item}/{item}/Subtitles/{tail}")
        everybody("GET", f"/Videos/{item}/{item}/Subtitles/1/0/Stream.vtt")
    ask("kid", "GET", f"/Videos/{items['one']}/{items['one']}/Subtitles/1/0/Other.vtt")
    for path in (f"/Videos/{NONE}/stream", f"/Videos/{BAD}/stream", f"/Videos/{items['series']}/stream", f"/Items/{items['pieces']}/Download",
                 f"/Items/{items['pieces']}/File", f"/Videos/{items['pieces']}/stream", f"/Videos/{items['one']}/pack/{'0' * 32}/master.m3u8",
                 f"/Videos/{items['one']}/live/{'0' * 32}/main.m3u8"):
        everybody("GET", path)


def tickets(ids):
    """What playback answers hand out, and what those addresses give"""
    waited = []
    items = ids["items"]
    for name in ("one", "two", "many", "pieces", "series", "episode"):
        for label, body in PROFILES:
            s, j, _ = ask("kid", "POST", f"/Items/{items[name]}/PlaybackInfo", body, note=f"{name} {label}")
            if s != 200:
                continue
            ticket, source = j["PlaySessionId"], j["MediaSources"][0]
            if label not in ("direct", "no-mkv", "narrow"):
                continue
            url = source.get("TranscodingUrl")
            if url:
                ask("-", "GET", url, note=f"{name} {label}")
                base = url.split("?")[0].rsplit("/", 1)[0]
                if "/live/" in url:
                    # A piece that nothing makes is waited for 9 seconds: once is enough
                    pieces = ["v.m3u8", "a.m3u8", "nothing"] + ([] if waited else ["v-start.mp4"])
                    waited.append(name)
                    for piece in pieces:
                        ask("-", "GET", f"{base}/{piece}", note=f"{name} {label}")
                    ask("boss", "GET", "/_module/live", headers={"Authorization": f"Bearer {MODULE}"})
                    ask("boss", "POST", "/_module/live/1", {"error": "nothing"}, headers={"Authorization": f"Bearer {MODULE}", "Content-Type": "application/json"})
                    ask("kid", "DELETE", f"/Videos/ActiveEncodings?playSessionId={ticket}")
                else:
                    s2, text, _ = ask("-", "GET", url, show=False)
                    for piece in [x for x in text.decode().split("\n") if x and not x.startswith("#")][:3]:
                        ask("-", "GET", f"{base}/{piece}", note=f"{name} piece")
                    ask("-", "GET", f"{base}/other.ts")
                    ask("-", "GET", f"{url}?sound=0", note=f"{name} {label}")
            for stream in source.get("MediaStreams", []):
                if stream.get("DeliveryUrl"):
                    ask("-", "GET", stream["DeliveryUrl"], note=f"{name} {label}")
            ask("-", "GET", f"/Videos/{items[name]}/stream?PlaySessionId={ticket}", note=f"{name} {label}")
    ask("boss", "POST", f"/Items/{items['one']}/PlaybackInfo?audioStreamIndex=1&maxStreamingBitrate=500", {})
    ask("boss", "GET", f"/Items/{items['one']}/PlaybackInfo?userId={ids['kid']}")


def main():
    with socket.socket() as s:
        if s.connect_ex(("127.0.0.1", PORT)) == 0:
            sys.exit(f"port {PORT} is in use")
    shutil.rmtree(HOME, ignore_errors=True)
    HOME.mkdir(parents=True)
    films()
    data = HOME / "data"
    config(data)
    command("--version")
    command("--help")
    command("--port", "x")
    command("--data")
    command("--data", str(data), "--add-user", "boss", stdin=b"pw1234\n")
    command("--data", str(data), "--add-user", "kid", stdin=b"pw1234\n")
    command("--data", str(data), "--add-user", "kid", stdin=b"pw1234\n")
    command("--data", str(data), "--add-user", "none", stdin=b"\n")

    server = Server(data, env={"MODULE_TOKEN": MODULE})
    ids = {"kid": sign_in("kid")["User"]["Id"], "boss": sign_in("boss")["User"]["Id"]}
    for body in ({}, {"Username": "kid", "Pw": "wrong"}, {"Username": "nobody", "Pw": "wrong"}, {"Username": "", "Pw": ""}):
        ask("-", "POST", "/Users/AuthenticateByName", body)
    ask("-", "POST", "/Users/AuthenticateByName", {"Username": "kid", "Pw": "pw1234"}, headers={"Authorization": None})
    s, j, _ = ask("boss", "GET", "/Items?recursive=true&sortBy=SortName&fields=Path", show=False)
    by = {}
    for i in j["Items"]:
        by.setdefault((i["Type"], i["Name"]), i["Id"])
        by.setdefault((i["Type"], None), i["Id"])
    s, v, _ = ask("boss", "GET", "/UserViews", show=False)
    ids["items"] = {"one": by["Movie", "Clip One"], "two": by["Movie", "Clip Two"], "many": by["Movie", "Many Tracks"], "pieces": by["Movie", "Pieces"],
                    "series": by["Series", None], "season": by["Season", None], "episode": by["Episode", None], "view": v["Items"][0]["Id"]}
    ids["one"], ids["series"] = ids["items"]["one"], ids["items"]["series"]
    lines.append(("-- found: " + " ".join(sorted(f"{t}:{n}" for t, n in by if n)), None))

    browse(ids)
    files(ids)
    tickets(ids)

    # The program that runs the server
    hub = {"Authorization": f"Bearer {MODULE}"}
    for path in ("health", "status", "convert", "convert/next", "live", "metrics", "activity", "users", "waiting", "nothing"):
        ask("-", "GET", f"/_module/{path}", headers=hub, numbers=path == "metrics", sort=path == "users")
        ask("-", "GET", f"/_module/{path}", headers={"Authorization": "Bearer wrong-token-0123456789"}, note="(wrong token)")
    for method, path, body in (("POST", "scan", None), ("POST", "reload", None), ("POST", "convert/now", {"name": "x", "percent": 1}),
                               ("POST", f"convert/{ids['one']}", {"error": "no", "final": False}), ("DELETE", "convert", None),
                               ("POST", "settings", {"serverName": "Same"}), ("POST", "update", None), ("POST", "sign-in", None),
                               ("POST", "users", {"username": "mod", "password": "pw1234"}), ("POST", "users", {"username": "mod", "password": "pw1234"}),
                               ("POST", "waiting/" + NONE, None), ("DELETE", "waiting/" + NONE, None), ("POST", "live/x", {})):
        ask("-", method, f"/_module/{path}", body, headers=hub)
    s, users, _ = ask("-", "GET", "/_module/users", headers=hub)
    mod = next(u["id"] for u in users if u["username"] == "mod")
    for method, path, body in (("POST", f"users/{mod}/password", {"password": "1"}), ("POST", f"users/{mod}/password", {"password": "pw5678"}),
                               ("POST", f"users/{NONE}/password", {"password": "pw5678"}), ("POST", f"users/{mod}/folders", {"EnableAllFolders": False, "EnabledFolders": []}),
                               ("DELETE", f"users/{mod}", None), ("DELETE", f"users/{mod}", None)):
        ask("-", method, f"/_module/{path}", body, headers=hub)

    # The door for websites elsewhere, and requests that are wrong in one way or another
    for path in ("/Items", "/Crabaret/SignUp", "/_module/health", "/Users/AuthenticateByName"):
        ask("-", "OPTIONS", path, headers={"Origin": "http://elsewhere.example"})
        ask("-", "OPTIONS", path)
        ask("-", "GET", path, headers={"Origin": "http://elsewhere.example"})
    ask("kid", "POST", "/Sessions/Playing", b"{not json", headers={"Content-Type": "application/json"}, note="(bad json)")
    ask("kid", "GET", "/Items/Counts", b"{not json", note="(bad json)")
    ask("-", "POST", "/Users/AuthenticateByName", b"x" * 70_000, note="(too large)")
    ask("kid", "GET", "/Items/Counts", headers={"Authorization": None, "X-Emby-Token": tokens["kid"]}, note="(x-emby-token)")
    ask("kid", "GET", "/Items/Counts", headers={"Authorization": None, "X-MediaBrowser-Token": tokens["kid"]}, note="(x-mediabrowser-token)")
    ask("-", "GET", f"/Items/Counts?ApiKey={tokens['kid']}")
    ask("-", "GET", "/Items/Counts", headers={"Authorization": auth("x" * 32)}, note="(unknown token)")
    for who, extra in (("-", ""), ("kid", ""), ("kid", "?api_key")):
        head = {"Connection": "Upgrade", "Upgrade": "websocket", "Sec-WebSocket-Version": "13", "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ=="}
        h = "".join(f"{k}: {v}\r\n" for k, v in head.items())
        with socket.create_connection(("127.0.0.1", PORT), timeout=10) as c:
            query = f"?api_key={tokens[who]}" if who == "kid" else ""
            c.sendall(f"GET /socket{query} HTTP/1.1\r\nHost: x\r\n{h}\r\n".encode())
            time.sleep(0.3)
            got = c.recv(4096)
            first = got.split(b"\r\n")[0].decode()
            after = got.split(b"\r\n\r\n", 1)[1] if b"\r\n\r\n" in got else b""
            lines.append((f"{who:4} websocket {extra} -> {first}", re.sub(r'"MessageId":"[^"]*"', '"MessageId":"<id>"', after[2:].decode(errors="replace"))))

    # Watched, favourites, progress
    items = ids["items"]
    for who in ("kid", "boss"):
        for name in ("one", "series", "episode"):
            for path in ("UserPlayedItems", "UserFavoriteItems"):
                ask(who, "POST", f"/{path}/{items[name]}?datePlayed=2020-01-02T03:04:05Z")
                ask(who, "GET", f"/UserItems/{items[name]}/UserData")
                ask(who, "DELETE", f"/{path}/{items[name]}")
        ask(who, "POST", f"/UserItems/{items['two']}/UserData", {"PlaybackPositionTicks": 100, "Played": True, "IsFavorite": True, "PlayCount": 3, "LastPlayedDate": "2020-05-05T05:05:05Z"})
        ask(who, "GET", "/UserItems/Resume")
    for path in (f"/Users/{ids['kid']}/PlayedItems/{items['one']}", f"/Users/{ids['kid']}/FavoriteItems/{items['one']}"):
        ask("kid", "POST", path)
        ask("kid", "DELETE", path)
    ask("kid", "POST", f"/UserPlayedItems/{BAD}")
    ask("kid", "POST", f"/UserPlayedItems/{NONE}")
    ask("kid", "POST", f"/UserPlayedItems/{items['one']}?userId={ids['boss']}")
    ask("boss", "POST", f"/UserPlayedItems/{items['many']}?userId={ids['kid']}")
    report = {"ItemId": items["one"], "PositionTicks": 9_000_000, "IsPaused": False, "AudioStreamIndex": 1, "SubtitleStreamIndex": -1, "PlayMethod": "DirectPlay"}
    for step, body in (("", report), ("/Progress", {**report, "IsPaused": True}), ("/Ping", None), ("/Progress", report), ("/Stopped", report),
                       ("/Progress", {"ItemId": NONE}), ("/Stopped", {})):
        ask("kid", "POST", f"/Sessions/Playing{step}", body)
        ask("boss", "GET", "/Sessions?deviceId=kid")
    ask("kid", "POST", "/Sessions/Viewing", {})
    ask("kid", "POST", "/Sessions/Capabilities", {})
    ask("kid", "POST", "/Sessions/Capabilities/Full", {"PlayableMediaTypes": ["Video"], "DeviceProfile": {}, "SupportsMediaControl": True})
    ask("boss", "GET", "/Sessions?deviceId=kid")
    ask("kid", "DELETE", "/Videos/ActiveEncodings?playSessionId=none")
    ask("kid", "DELETE", f"/Items/{items['one']}")

    # Preferences and accounts
    for who in ("kid", "boss"):
        ask(who, "POST", "/DisplayPreferences/usersettings?client=emby", {"SortBy": "Name", "CustomPrefs": {"a": "b"}})
        ask(who, "GET", "/DisplayPreferences/usersettings?client=emby")
    ask("kid", "POST", "/DisplayPreferences/usersettings?client=emby", [1])
    ask("kid", "POST", "/DisplayPreferences/usersettings?client=big", {"x": "y" * 200_000})
    ask("kid", "POST", "/Users/Configuration", {"HidePlayedInLatest": False})
    ask("kid", "POST", f"/Users/{ids['kid']}/Configuration", {"HidePlayedInLatest": False})
    ask("kid", "POST", f"/Users/{ids['boss']}/Configuration", {})
    ask("kid", "POST", "/Users/Configuration", [1])
    ask("kid", "POST", "/Users/Configuration", {"x": "y" * 200_000})
    ask("kid", "GET", "/Users/Me")
    ask("kid", "POST", "/Users/New", {"Name": "x", "Password": "pw1234"})
    for body in ({}, {"Name": "kid", "Password": "pw1234"}, {"Name": "short", "Password": "1"}, {"Name": "Third Person", "Username": "third", "Password": "pw1234", "Email": "bad"}):
        ask("boss", "POST", "/Users/New", body)
    s, j, _ = ask("boss", "POST", "/Users/New", {"Name": "Third", "Password": "pw1234", "Email": "third@example.org"})
    third = j["Id"]
    secret("who", third)
    for who in ("-", "kid", "boss"):
        ask(who, "GET", f"/Users/{third}")
    for who, path, body in (
            ("kid", "/Users", {"Name": "Kid Name", "Email": "kid@example.org"}), ("kid", "/Users", {"Username": "other"}),
            ("kid", f"/Users/{third}", {"Name": "x"}), ("boss", f"/Users/{third}", {"Username": "third2", "Name": "T"}), ("boss", f"/Users/{third}", {"Username": "kid"}),
            ("boss", f"/Users/{NONE}", {}), ("boss", "/Users/nothing", {}), ("boss", f"/Users?userId={third}", {"Email": "bad"}),
            ("kid", f"/Users/{third}/Policy", {}), ("boss", f"/Users/{third}/Policy", {"EnableAllFolders": False, "EnabledFolders": [ids['items']['view']]}),
            ("boss", f"/Users/{third}/Policy", {"IsDisabled": True}), ("boss", f"/Users/{third}/Policy", {"MaxActiveSessions": 1}),
            ("boss", f"/Users/{third}/Policy", {"EnabledFolders": ["nothing"], "EnableAllFolders": False}), ("boss", f"/Users/{ids['boss']}/Policy", {"IsAdministrator": False}),
            ("boss", f"/Users/{NONE}/Policy", {})):
        ask(who, "POST", path, body, note=json.dumps(body)[:80])
    ask("boss", "GET", f"/Items?recursive=true&sortBy=SortName&userId={third}")
    ask("boss", "GET", f"/UserViews?userId={third}")
    ask("boss", "GET", f"/Users/{third}")

    # Settings, scans, and finding titles
    for who in ("kid", "boss"):
        ask(who, "POST", "/Library/Refresh")
        time.sleep(0.6)
        ask(who, "POST", f"/Items/{items['one']}/Refresh")
        time.sleep(0.6)
        ask(who, "POST", f"/ScheduledTasks/Running/{SCAN}")
        time.sleep(0.6)
        ask(who, "POST", "/Crabaret/Update")
        ask(who, "DELETE", "/Crabaret/Prepared")
        for kind, info in (("Movie", {"Name": "x"}), ("Series", {}), ("Book", {}), ("Movie", {"ProviderIds": {"Tmdb": "x"}}), ("Movie", {"ProviderIds": {"Imdb": "x"}})):
            ask(who, "POST", f"/Items/RemoteSearch/{kind}", {"SearchInfo": info}, note=json.dumps(info))
        for item, body in ((items["one"], {}), (items["one"], {"ProviderIds": {"Tmdb": "5"}}), (items["episode"], {}), (NONE, {})):
            ask(who, "POST", f"/Items/RemoteSearch/Apply/{item}", body, note=json.dumps(body))
        for body in ([1], {"nothing": 1}, {"serverName": ""}, {"prepare": "x"}, {"port": 1}, {"prepareGb": 0}, {"tmdbKey": "somekey"}):
            ask(who, "POST", "/Crabaret/Settings", body, note=json.dumps(body))
        ask(who, "GET", "/Crabaret/Settings")
        ask(who, "POST", "/Crabaret/Settings", {"tmdbKey": ""})
    ask("kid", "DELETE", "/Devices?id=none")
    ask("boss", "DELETE", "/Devices?id=none")

    # Passwords, then signing out and deleting
    for who, path, body in (("kid", "/Users/Password", {"NewPw": "1"}), ("kid", "/Users/Password", {"NewPw": "pw5678", "CurrentPw": "wrong"}),
                            ("kid", f"/Users/{ids['boss']}/Password", {"NewPw": "pw5678"}), ("kid", f"/Users/{ids['kid']}/Password", {"NewPw": "pw5678", "CurrentPw": "pw1234"}),
                            ("boss", f"/Users/{third}/Password", {"NewPw": "pw5678"}), ("boss", f"/Users/{NONE}/Password", {"NewPw": "pw5678"})):
        ask(who, "POST", path, body, note=json.dumps(body))
    sign_in("kid", "pw5678")
    ask("kid", "POST", "/Sessions/Logout")
    ask("kid", "GET", "/Users/Me")
    for who, path in (("kid", third), ("boss", ids["boss"]), ("boss", third), ("boss", third), ("boss", BAD)):
        ask(who, "DELETE", f"/Users/{path}")
    for n in range(8):
        ask("-", "POST", "/Users/AuthenticateByName", {"Username": "guess", "Pw": "wrong"}, note=str(n))
    ask("boss", "GET", "/System/ActivityLog/Entries?limit=10")
    ask("boss", "POST", "/System/Restart")
    server.p.wait(20)
    server.stop()

    # Started again without the program that runs it, and with the media door open
    tokens.update(kid=None, boss=None)
    server = Server(data)
    sign_in("boss")
    ask("boss", "POST", "/System/Restart")
    ask("-", "GET", "/_module/status", headers=hub)
    ask("boss", "POST", "/Crabaret/Settings", {"mediaSignIn": False})
    for path in (f"/Videos/{items['one']}/stream", f"/Items/{items['one']}/Download", f"/Videos/{items['one']}/{items['one']}/Subtitles/1/0/Stream.vtt",
                 f"/Videos/{items['pieces']}/stream", f"/Videos/{NONE}/stream", "/Items"):
        ask("-", "GET", path)
    ask("boss", "POST", "/_module/stop", headers=hub)
    server.stop()

    # A new server: the first administrator from a browser, then sign-up
    new = HOME / "new"
    config(new, setUpFromOtherDevices=True)
    tokens.update(kid=None, boss=None)
    server = Server(new)
    page = {"Authorization": None}
    form = {"Username": "first", "Name": "First One", "Email": "first@example.org", "Password": "pw1234"}
    for path in ("/Crabaret/Welcome", "/Crabaret/Start/" + "k" * 40, "/Crabaret/Start/wrong", "/System/Info/Public"):
        ask("-", "GET", path)
    ask("-", "POST", "/Crabaret/SignUp", form)
    ask("-", "POST", "/Crabaret/SetUp", b"x=1", headers={"Content-Type": "application/x-www-form-urlencoded"})
    ask("-", "POST", "/Crabaret/SetUp", {**form, "Password": "1"})
    ask("-", "POST", "/Crabaret/SetUp", {**form, "Username": "a b c !"})
    ask("-", "POST", "/Crabaret/SetUp", form)
    ask("-", "POST", "/Crabaret/SetUp", form)
    ask("-", "GET", "/Crabaret/Welcome")
    ask("-", "GET", "/Crabaret/Start/" + "k" * 40)
    ask("-", "POST", "/Crabaret/SignUp", form)
    sign_in("first")
    tokens["boss"] = tokens["first"]
    ask("boss", "POST", "/Crabaret/Settings", {"openSignUp": True})
    ask("-", "POST", "/Crabaret/SignUp", {**form, "Username": "first"})
    made = []
    for name in ("waiting1", "waiting2", "waiting3"):
        s, j, _ = ask("-", "POST", "/Crabaret/SignUp", {**form, "Username": name, "Name": name}, note=name)
        made.append(j["Id"])
        secret("who", j["Id"])
    ask("-", "POST", "/Users/AuthenticateByName", {"Username": "waiting1", "Pw": "pw1234"})
    ask("boss", "GET", "/Crabaret/Waiting")
    ask("boss", "POST", f"/Crabaret/Waiting/{made[0]}", {})
    ask("boss", "POST", f"/Crabaret/Waiting/{made[0]}", {"EnableAllFolders": True})
    ask("boss", "DELETE", f"/Crabaret/Waiting/{made[1]}")
    ask("boss", "DELETE", f"/Crabaret/Waiting/{made[1]}")
    ask("boss", "POST", f"/Crabaret/Waiting/{NONE}", {})
    ask("boss", "POST", "/Crabaret/Settings", {"signUpApproval": False, "signUpAllFolders": True})
    for n in range(4, 9):
        ask("-", "POST", "/Crabaret/SignUp", {**form, "Username": f"person{n}", "Name": f"person{n}"}, note=str(n))
    ask("boss", "GET", "/Users", sort=True)
    server.stop()

    for name in ("data", "new"):
        text = (HOME / f"{name}.log").read_text()
        text = re.sub(r"(?m)^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d ", "", text)
        # Scans and the online search run beside the requests: when their lines come, how many scans
        # there are and whether a search gets going is chance. Each kind of scan line is kept once.
        log = text.split("\n")
        log = [re.sub(r"\d+ ms$", "<n> ms", x) for x in log]
        scans = [x for x in log if x.startswith("scan finished")]
        online = ("looking up ", "The Movie Database could not be reached")
        text = "\n".join([x for x in log if x not in scans and not x.startswith(online)] + sorted(set(scans)))
        lines.append((f"-- log of {name}", text))

    short, full = [], []
    for n, (line, body) in enumerate(lines):
        line = clean(line)
        if body is None:
            short.append(line)
            full.append(line)
            continue
        body = clean(body)
        short.append(f"{line} | {hashlib.sha256(body.encode()).hexdigest()[:16]}")
        full.append(f"#{n} {line}\n{body}")
    OUT.write_text("\n".join(short) + "\n")
    pathlib.Path(f"{OUT}.bodies").write_text("\n".join(full) + "\n")
    print(f"{sum(1 for x, b in lines if b is not None and not x.startswith('--'))} requests, {len(lines)} lines in {OUT}")


main()
