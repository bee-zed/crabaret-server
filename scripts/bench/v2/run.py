#!/usr/bin/env python3
"""The benchmark of docs/benchmarks/plan.md, sitting 1. See README.md for how to use it.
usage: run.py <settings.json> check | prepare [--stop-own] | trial <server> [--record] | run <part> [most runs] | status <part> | summary <part> | extra battery|convert|many <server or none> [minutes] | restore"""
import fcntl, gzip, hashlib, http.server, json, os, re, signal, shutil, subprocess, sys, threading, time, urllib.error, urllib.parse, urllib.request
sys.dont_write_bytecode = True; HERE = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, HERE)
import analyse
from device import Laptop, Phone, Setup

C = json.load(open(sys.argv[1])); OUT = os.path.expanduser(C['folder']); os.makedirs(OUT, exist_ok=True); R = C['rules']; T = C['times']
D = Laptop(os.path.join(OUT, 'tmp')) if C['device'] == 'laptop' else Phone(C['device'].removeprefix('adb:'))
if D.kind == 'laptop': os.makedirs(D.tmp, exist_ok=True)
TOOL = os.path.expanduser(C['tools']); LOCAL = f'{TOOL}/tool-linux'; NODE = {**os.environ, 'NODE_PATH': os.path.expanduser(C['node_modules_in'])}
def log(*a): print(time.strftime('%H:%M:%S'), *a, flush=True)
def save(file, data, mode=0o644):
    """Whole or not at all, also when the power goes"""
    t = file + '.new'
    with os.fdopen(os.open(t, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, mode), 'w') as f: json.dump(data, f, indent=1); f.flush(); os.fsync(f.fileno())
    os.replace(t, file); d = os.open(os.path.dirname(file), os.O_RDONLY); os.fsync(d); os.close(d)

class Invalid(Exception):
    """The run went wrong in a way that says something about the run, not about the setup. It is kept, and done again."""

# ---- talking to a server
class Server:
    def __init__(self, key): self.key = key; self.s = C['servers'][key]; self.base = f"http://{C['address']}:{self.s['port']}"; self.token = self.load(); self.me = None
    TOKENS = os.path.join(OUT, 'tokens.json')
    def load(self):
        try: return json.load(open(self.TOKENS)).get(self.key, '')
        except OSError: return ''
    def ask(self, m, p, b=None, t=30):
        h = {'Content-Type': 'application/json', 'Authorization': f'MediaBrowser Client="Bench", Device="Bench", DeviceId="bench-runner", Version="2", Token="{self.token}"'}
        with urllib.request.urlopen(urllib.request.Request(self.base + p, method=m, data=None if b is None else json.dumps(b).encode(), headers=h), timeout=t) as r: d = r.read(); return json.loads(d) if d else None
    def up(self):
        try: self.ask('GET', '/System/Info/Public', t=3); return True
        except (OSError, ValueError): return False
    def sign_in(self):
        pw = os.environ.get(self.s['password_in'])
        if not pw: raise Setup(f"set the password in {self.s['password_in']}")
        self.token = ''; r = self.ask('POST', '/Users/AuthenticateByName', {'Username': self.s['user'], 'Pw': pw}); self.token = r['AccessToken']; old = {}
        if os.path.exists(self.TOKENS): old = json.load(open(self.TOKENS))
        save(self.TOKENS, {**old, self.key: self.token}, 0o600)
    def who(self):
        if not self.me: self.me = self.ask('GET', '/Users/Me')['Id']
        return self.me
    def films(self): return self.ask('GET', f'/Items?userId={self.who()}&recursive=true&includeItemTypes=Movie,Episode&sortBy=SortName')['Items']
    def right_one(self):
        """The server that is meant, with the films that are meant, and nothing that works in the background"""
        i = self.ask('GET', '/System/Info/Public')
        if i['ServerName'] != self.s['server_name']: raise Setup(f"port {self.s['port']} belongs to another server")
        names = sorted(x['Name'] for x in self.films()); want = sorted(self.s.get('films', C['films']))
        if names != want: raise Setup(f"{self.s['name']} has {len(names)} films, {len(want)} are meant, or their names differ")
        for l in self.ask('GET', '/Library/VirtualFolders'):
            o = l.get('LibraryOptions') or {}
            if any(t.get('MetadataFetchers') or t.get('ImageFetchers') for t in o.get('TypeOptions') or []) and o.get('EnableInternetProviders', True): raise Setup(f"{self.s['name']} looks for descriptions online")
        try:
            if self.ask('GET', '/Crabaret/Settings')['values'].get('hasTmdbKey'): raise Setup(f"{self.s['name']} has a key for posters online")
        except urllib.error.HTTPError as e:
            if e.code != 404: raise
        return i['Version']
    def busy(self): return [t['Name'] for t in self.ask('GET', '/ScheduledTasks') if t['State'] != 'Idle']

# ---- watching the phone during a run
class Watch:
    def __init__(self, server, folder, record):
        self.server, self.record, self.folder = server, record, folder; self.windows, self.t0 = {}, time.time(); self.film = 0; self.state = {'server': server.s['name'] if server else 'No server', 'phase': '', 'live': [], 'numbers': []}; self.parts = []; self.helpers = []
        D.leftovers(); D.sh(f'mkdir -p {D.tmp}; rm -f {D.tmp}/*'); D.push(f'{TOOL}/{D.tool}', f'{D.tmp}/tool'); D.sh(f'chmod 755 {D.tmp}/tool'); self.sync()
        self.uid = D.uid(server.s['package']) if server else -1; self.pids = set()
        D.background(f"{D.tmp}/tool sample {D.tmp}/use.tsv 0 {D.tmp}/stop {self.uid}")
        if record: self.page()
    def sync(self):
        """How far the phone's own clock is from ours: the quickest of several looks"""
        best = None
        for _ in range(7):
            a = time.time(); up = float(D.sh('cat /proc/uptime').split()[0]); b = time.time()
            if best is None or b - a < best[0]: best = (b - a, up - (a + b) / 2)
        self.offset = best[1]
    def phase(self, name): self.state['phase'] = name; log('  ' + name); return Part(self, name)
    def number(self, name, value): self.state['numbers'] = [x for x in self.state['numbers'] if x[0] != name][-9:] + [(name, value)]
    def tail(self, n): return [list(map(float, l.split('\t'))) for l in D.sh(f'tail -n {n} {D.tmp}/use.tsv.live').splitlines() if l.count('\t') == 4]
    # ---- pictures for the video
    def page(self):
        w = self; page = open(f'{HERE}/results.html', 'rb').read()
        class H(http.server.BaseHTTPRequestHandler):
            def do_GET(self): b, k = (json.dumps({**w.state, 'live': w.state['live'][-120:]}).encode(), 'application/json') if self.path == '/state' else (page, 'text/html'); self.send_response(200); self.send_header('Content-Type', k); self.send_header('Content-Length', str(len(b))); self.end_headers(); self.wfile.write(b)
            def log_message(self, *a): pass
        self.web = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H); threading.Thread(target=self.web.serve_forever, daemon=True).start(); time.sleep(1.5)
        f = D.follow(f'tail -n 1 -F {D.tmp}/use.tsv.live'); self.helpers.append(f)
        def read():
            for l in f.stdout:
                try: self.state['live'].append(list(map(float, l.split('\t'))))
                except ValueError: pass
        threading.Thread(target=read, daemon=True).start()
        self.helpers.append(subprocess.Popen(['node', f'{HERE}/record-page.mjs', f'http://127.0.0.1:{self.web.server_port}/', f'{self.folder}/laptop.webm'], env=NODE, stdout=subprocess.DEVNULL, start_new_session=True))
    def film_phone(self, name):
        """Android stops a recording after 3 minutes, so it goes in pieces"""
        if not self.record or D.kind == 'laptop': return
        self.film += 1; p = f'{D.tmp}/{self.film:02}-{name}'; D.background(f"rm -f {D.tmp}/cut; i=1; while [ ! -e {D.tmp}/cut ]; do screenrecord --size {C['recording']['size']} --bit-rate {C['recording']['bits']} --time-limit 170 {p}-$i.mp4; i=$((i+1)); done; touch {D.tmp}/cut-done"); time.sleep(1.5)
    def cut(self):
        if not self.record or D.kind == 'laptop': return
        D.sh(f'touch {D.tmp}/cut; pkill -INT screenrecord'); end = time.time() + 15
        while 'cut-done' not in D.sh(f'ls {D.tmp}') and time.time() < end: time.sleep(0.3)
        D.sh(f'rm -f {D.tmp}/cut-done')
    def end(self):
        D.sh(f'touch {D.tmp}/stop'); time.sleep(1.6)
        for h in self.helpers: h.terminate()
        for h in self.helpers:
            try: h.wait(20)
            except subprocess.TimeoutExpired: h.kill()
        if self.record: self.web.shutdown()
        t = f'{self.folder}/use.tsv'; D.pull(f'{D.tmp}/use.tsv', t); self.rows = analyse.read(t)
        with open(t, 'rb') as a, gzip.open(t + '.gz', 'wb') as b: shutil.copyfileobj(a, b)
        os.remove(t)
        if self.record and D.kind == 'phone':
            for f in D.sh(f'ls {D.tmp}').split():
                if f.endswith('.mp4'): D.pull(f'{D.tmp}/{f}', f'{self.folder}/phone-{f}')
        D.sh(f'rm -rf {D.tmp}/*')
    def is_server(self): return analyse.mine(self.uid, self.pids, D.kind == 'laptop')
    def look(self, name):
        """Which processes belong to the server, and their memory. Slow: only between the measured parts."""
        now = D.server_pids(self.server.s); self.pids |= now; m = D.memory(now); return {'programs': m, 'total_mb': round(sum(m.values()), 1), 'processes': len(now)}
class Part:
    def __init__(self, w, name): self.w, self.name = w, name
    def __enter__(self): self.a = time.time(); return self
    def __exit__(self, *e): self.w.windows[self.name] = [self.a + self.w.offset, time.time() + self.w.offset]

# ---- the parts of a run
def ready_for_a_run(server, record):
    s = D.state()
    if s['model'] != C['model']: raise Setup(f"this is a {s['model']}, not the {C['model']}")
    if s['battery'] < R['battery_at_least'] or not s['charging'] and R.get('must_charge', True): raise Setup(f"battery {s['battery']} %, charging: {s['charging']}. It must charge and be above {R['battery_at_least']} %")
    if s['locked']: raise Setup('the phone is locked')
    if s['free_gb'] < (1.2 if record else 0.3): raise Setup(f"only {s['free_gb']} GB free on the phone")
    if record and shutil.disk_usage(OUT).free < 3e9: raise Setup('less than 3 GB free on the laptop')
    if D.kind == 'phone':
        if C.get('own_app') and D.running(C['own_app']): raise Setup("the owner's own server is running: see prepare --stop-own")
        if not os.path.exists(f'{OUT}/settings-before.json'): raise Setup('run prepare first')
    return s
def laptop_busy(seconds=3):
    """How busy the laptop is: it plays the films, so its other work would slow them down"""
    def look(): f = list(map(int, open('/proc/stat').readline().split()[1:9])); return sum(f), f[3] + f[4]
    a = look(); time.sleep(seconds); b = look(); return round(100 - (b[1] - a[1]) * 100 / max(1, b[0] - a[0]), 1)
def quiet(w):
    """Waits until the phone is cool and has nothing to do; gives up after a while"""
    end, n = time.time() + T['quiet_at_most'], T['quiet']
    while True:
        l = w.tail(n); s = D.state(); calm = len(l) >= n and sum(x[1] for x in l) / len(l) < R['quiet_percent'] and max(x[1] for x in l) < R['quiet_spike_percent']; cool = s['temperature'] <= R['heat_at_most'] and (s['thermal'] or 0) <= R['thermal_status_at_most']
        busy = laptop_busy() if calm and cool else None
        if calm and cool and busy <= R['laptop_percent_at_most']: return {'laptop_percent': busy, 'temperature': s['temperature'], 'thermal': s['thermal'], 'waited_s': round(time.time() - w.t0)}
        if time.time() > end: raise Invalid(f"not quiet in time: laptop {laptop_busy()} %, phone {s['temperature']} °C, heat status {s['thermal']}, average {sum(x[1] for x in l) / max(1, len(l)):.1f} %, busiest second {max((x[1] for x in l), default=0):.0f} %")
        time.sleep(10) # looking is work for the phone too
def wifi(w):
    port = C.get('wifi_port', 8079); D.background(f"{D.tmp}/tool serve {port} {T['wifi'] + 6}"); time.sleep(1); o = subprocess.run([LOCAL, 'get', f"{C['address']}:{port}", str(T['wifi']), '4'], capture_output=True, text=True).stdout
    if not o: raise Invalid('the speed of the Wi-Fi could not be measured')
    time.sleep(5); return float(o.split()[1])
def start(w, server):
    """Ready means: a signed-in question about the library gets the right answer. Not just any answer: a server may give one before it can be used."""
    began = D.start(server.s); want = len(server.s.get('films', C['films'])); first = None; end = began + T['start_at_most']
    while time.time() < end:
        try:
            n = server.ask('GET', '/Items/Counts', t=2); first = first or time.time() - began
            if n['MovieCount'] + n['EpisodeCount'] == want: return {'ready_s': round(time.time() - began, 2), 'first_answer_s': round(first, 2)}
        except urllib.error.HTTPError as e:
            first = first or time.time() - began
            if e.code in (401, 403) and time.time() - began > 20: raise Setup('the saved sign-in is no longer valid: run check')
        except (OSError, ValueError): pass
        time.sleep(0.05)
    raise Invalid('the server was not ready in time')
def settle(server):
    end = time.time() + T['tasks_at_most']
    while (b := server.busy()):
        if time.time() > end: raise Invalid('still working in the background: ' + ', '.join(b))
        time.sleep(2)
def questions(server):
    me = server.who(); f = server.ask('GET', f'/Items?userId={me}&recursive=true&includeItemTypes=Movie&searchTerm={urllib.parse.quote(C["film"])}')['Items'][0]['Id']; v = server.ask('GET', f'/UserViews?userId={me}')['Items'][0]['Id']
    q = [('server information', 'GET', '/System/Info/Public'), ('home: libraries', 'GET', f'/UserViews?userId={me}'), ('home: continue watching', 'GET', f'/UserItems/Resume?userId={me}&limit=12&mediaTypes=Video'), ('home: newest', 'GET', f'/Items/Latest?userId={me}&parentId={v}&limit=16'),
         ('list of films', 'GET', f'/Items?userId={me}&recursive=true&includeItemTypes=Movie&sortBy=SortName&limit=50&fields=PrimaryImageAspectRatio,Overview'), ('search', 'GET', f'/Items?userId={me}&recursive=true&searchTerm=a&limit=24'), ('one film', 'GET', f'/Items/{f}?userId={me}'), ('ready to play', 'POST', f'/Items/{f}/PlaybackInfo?userId={me}', '{}')]
    if C.get('poster', True): q.append(('poster', 'GET', f'/Items/{f}/Images/Primary?fillWidth=300&quality=90'))
    return f, q
def pages(w, server, q, where):
    l = f'{OUT}/list.tsv'; open(l, 'w').write('\n'.join('\t'.join(x) for x in q)); n = T['times_each']
    if where == 'phone': D.push(l, f'{D.tmp}/list.tsv'); o = D.sh(f"BENCH_TOKEN={server.token} {D.tmp}/tool hit 127.0.0.1:{server.s['port']} {D.tmp}/list.tsv {n}", 300)
    else: o = subprocess.run([LOCAL, 'hit', f"{C['address']}:{server.s['port']}", l, str(n)], capture_output=True, text=True, timeout=300, env={**os.environ, 'BENCH_TOKEN': server.token}).stdout
    out = {}
    for f in (x.split('\t') for x in o.splitlines()):
        if f[1] != f[2]: raise Invalid(f'{f[0]}: only {f[1]} of {f[2]} questions were answered')
        out[f[0]] = {'middle_ms': float(f[4]), 'p95_ms': float(f[5]), 'most_ms': float(f[6]), 'bytes': int(f[3])}
    if len(out) != len(q): raise Invalid('not all questions were asked')
    return out
def viewers(w, server, film, method='DirectPlay', single=False):
    """Real players. Every step becomes a part of its own, on the phone's clock."""
    steps = C['viewers']; o = {'base': server.base, 'user': server.s['user'], 'film': film, 'steps': steps, 'window': T['step'], 'single': single, 'method': method, 'profiles': f'{OUT}/profiles', 'video': f'{w.folder}/viewer.webm' if w.record else None}
    p = subprocess.Popen(['node', f'{HERE}/viewers.mjs', json.dumps(o)], env={**NODE, 'BENCH_PW': os.environ[server.s['password_in']]}, stdout=subprocess.PIPE, text=True, start_new_session=True); out, begun, idle = {'steps': []}, 0, None
    def laptop(): f = list(map(int, open('/proc/stat').readline().split()[1:9])); return sum(f), f[3] + f[4]
    kill = threading.Timer(T['viewers_at_most'], lambda: os.killpg(p.pid, signal.SIGKILL)); kill.start()
    for l in p.stdout:
        e = json.loads(l); name = lambda: 'film' if e['event'] == 'film' else f"{e['viewers']} viewers"
        if e['event'] == 'begin': begun, idle = e['at'] / 1000, laptop(); w.state['phase'] = 'One film' if e['step'] == 'film' else f"{e['step']} viewers"; log('  ' + w.state['phase'])
        elif e['event'] in ('film', 'step'):
            z = laptop(); w.windows[name()] = [begun + w.offset, e['at'] / 1000 + w.offset]; e['laptop_cpu_percent'] = round(100 - (z[1] - idle[1]) * 100 / max(1, z[0] - idle[0]), 1)
            if e['event'] == 'film': out['film'] = e; w.number('Film starts after', f"{e['start_ms'] / 1000:.1f} s")
            else: out['steps'].append(e); w.number(f"{e['viewers']} viewers", 'a film pauses' if max(e['starved_ms']) > R['pause_ms'] else 'all play')
        elif e['event'] == 'failed': out['why'] = e['why']
    p.wait(); kill.cancel()
    if 'why' in out or 'film' not in out or not single and len(out['steps']) != len(steps): raise Invalid('viewers: ' + out.get('why', 'ended early'))
    good = [s['viewers'] for s in out['steps'] if max(s['starved_ms']) <= R['pause_ms']]; bad = [s['viewers'] for s in out['steps'] if s['viewers'] not in good]
    if out['film']['laptop_cpu_percent'] > R['laptop_playing_at_most']: raise Invalid(f"the laptop was too busy to judge a film: {out['film']['laptop_cpu_percent']} %")
    out['laptop_was_the_limit_from'] = min([s['viewers'] for s in out['steps'] if s['laptop_cpu_percent'] >= 90], default=0) # 0: never
    out['most_without_pause'] = max([n for n in good if not bad or n < min(bad)], default=0); return out
def ramp(w, server, film, most):
    """More viewers than the laptop can show: a program reads at the speed of a film, until one falls behind or the Wi-Fi is full"""
    rate = C['ramp']['bits'] / 8; out = []
    for n in C['ramp']['viewers']:
        o = subprocess.run([LOCAL, 'stream', f"{C['address']}:{server.s['port']}", f'/Videos/{film}/stream?static=true&mediaSourceId={film}', str(n), str(T['ramp_step']), str(rate)], capture_output=True, text=True, timeout=120, env={**os.environ, 'BENCH_TOKEN': server.token}).stdout.split()
        if not o: raise Invalid('the simulated viewers did not end')
        r = dict(zip(o[::2], map(float, o[1::2]))); r['fine'] = r['failed'] == 0 and r['behind_s'] <= R['behind_s']; out.append(r); log(f"    {n} simulated: {r['mb_s']} MB/s, {r['behind_s']} s behind")
        if not r['fine'] or n * rate / 1e6 > most: break
    good = [int(r['viewers']) for r in out if r['fine']]; return {'bits_each': C['ramp']['bits'], 'steps': out, 'most_viewers': max(good, default=0), 'most_mb_s': max(r['mb_s'] for r in out), 'share_of_wifi_percent': round(max(r['mb_s'] for r in out) * 100 / most)}

def filled(x, at=''):
    """Every number that is missing"""
    if x is None or x == '' or x == {} or x == [] or isinstance(x, float) and x != x: return [at]
    return [m for k, v in (x.items() if isinstance(x, dict) else enumerate(x) if isinstance(x, list) else ()) for m in filled(v, f'{at}/{k}') if not re.search(r'/(errors|starts_ms|disturbers|note|thermal)$', m)]
def one(key, record, folder):
    server = Server(key); r = {'server': key, 'name': server.s['name'], 'recording': record, 'when': time.strftime('%Y-%m-%d %H:%M:%S'), 'device': C['model'], 'versions': C['versions'], 'numbers': {}, 'spoiled': []}; n = r['numbers']; r['before'] = ready_for_a_run(server, record)
    for k in C['servers']: D.stop(C['servers'][k])
    if server.up(): raise Setup(f"something else answers on port {server.s['port']}")
    os.makedirs(folder, exist_ok=True); D.home() if C.get('leave_others') else D.clear(); w = Watch(server, folder, record); lost = getattr(D, 'lost', 0)
    try:
        w.state['phase'] = 'Waiting until the phone is cool and quiet'; r['quiet'] = quiet(w)
        with w.phase('Nothing runs (baseline)'): time.sleep(T['baseline'])
        if not C.get('short'):
            with w.phase('Speed of the Wi-Fi'): n['wifi_mb_s'] = wifi(w)
        w.film_phone('start')
        with w.phase('Start'): n['start'] = start(w, server)
        w.number('Ready after', f"{n['start']['ready_s']} s"); r['server_version'] = server.right_one(); film, q = questions(server); w.cut(); settle(server); n['memory_app_open'] = w.look('open'); D.home(); time.sleep(T['settle'])
        with w.phase('At rest'): time.sleep(T['rest'])
        n['memory_at_rest'] = w.look('rest'); w.number('Memory at rest', f"{n['memory_at_rest']['total_mb']:.0f} MB")
        if not C.get('short'):
            D.show(server.s); time.sleep(3); w.film_phone('pages')
            each = len(q) * (T['times_each'] + 3); used = D.server_cpu(w.pids)
            with w.phase('Pages over the network'): n['pages_network'] = pages(w, server, q, 'network')
            n['cpu_ms_per_question_network'] = round((D.server_cpu(w.pids) - used) * 1000 / each, 3)
            w.number('List of films', f"{n['pages_network']['list of films']['middle_ms']:.0f} ms"); w.cut()
            used = D.server_cpu(w.pids)
            with w.phase('Pages on the device itself'): n['pages_device'] = pages(w, server, q, 'phone')
            n['cpu_ms_per_question'] = round((D.server_cpu(w.pids) - used) * 1000 / each, 3); w.film_phone('viewers'); n['viewers'] = viewers(w, server, film); w.cut(); w.state['phase'] = 'Simulated viewers'
            with w.phase('Simulated viewers'): n['ramp'] = ramp(w, server, film, n['wifi_mb_s'])
            n['memory_after'] = w.look('after')
        r['server_version'] = server.right_one(); r['after'] = D.state(); n['size_mb'] = D.size_mb(server.s)
    except Invalid as e: r['spoiled'].append(str(e)); log('  spoiled:', e)
    except (OSError, subprocess.SubprocessError, KeyError, IndexError, ValueError) as e: r['spoiled'].append(f'{type(e).__name__}: {e}'); log('  spoiled:', repr(e))
    finally:
        w.cut(); w.end()
        for k in C['servers']: D.stop(C['servers'][k])
    if getattr(D, 'lost', 0) > lost: r['spoiled'].append('the connection to the phone was lost for a moment')
    return judge(r, w)
def judge(r, w):
    """The parts in numbers, and whether the run counts"""
    n, mine = r['numbers'], w.is_server(); r['windows'] = w.windows; use = n['use'] = {k: analyse.window(w.rows, *v, mine, k == 'Start') for k, v in w.windows.items()}
    if w.windows:
        a, b = min(v[0] for v in w.windows.values()), max(v[1] for v in w.windows.values()); r['busiest'] = analyse.busiest(w.rows, a, b, mine)
        for name, s in analyse.disturbers(w.rows, a, b, mine, R).items(): r['spoiled'].append(f"{name} used more than {R['percent']} % of the processor for {s} seconds")
        gaps = [y['up'] - x['up'] for x, y in zip(w.rows, w.rows[1:]) if a <= y['up'] <= b]
        if max(gaps, default=99) > 5: r['spoiled'].append(f'nothing was noted for {max(gaps, default=99):.0f} seconds')
    if r['spoiled']: return r
    base, rest = use['Nothing runs (baseline)'], use['At rest']
    if base and rest and 'note' not in base and 'note' not in rest: n['more_than_baseline'] = {'cpu_percent': round(rest['whole_cpu_percent'] - base['whole_cpu_percent'], 2), 'memory_taken_mb': base['free_mb'] - rest['free_mb']}
    if r['before']['model'] != r['after']['model'] or (r['after']['thermal'] or 0) > R['thermal_status_end']: r['spoiled'].append(f"the phone got too hot: status {r['after']['thermal']}")
    r['spoiled'] += [f'missing: {m}' for m in filled(n)]; return r

# ---- which run comes next
def schedule():
    """12 pairs. The first server of a pair changes every time; recording goes off, on, on, off, so that it falls on both orders alike."""
    a, b = C['order']; out = []
    if C.get('no_recording'): return [(f'{2 * i + j + 1:02}-{k}', k, False) for i in range(C.get('pairs', 6)) for j, k in enumerate(((a, b), (b, a))[i % 2])]
    for i in range(C.get('pairs', 12)):
        for k in ((a, b), (b, a))[i % 2]: out.append((f'{len(out) + 1:02}-{k}' + ('-recorded' if i % 4 in (1, 2) else ''), k, i % 4 in (1, 2)))
    return out
def frozen():
    """The rules may be tuned in the trials. From the first counted run on they stay the same, for all parts."""
    f = f'{OUT}/frozen-rules.json'; now = {k: C[k] for k in ('rules', 'times', 'viewers', 'ramp', 'films', 'film', 'order')}; now.update({k: C[k] for k in ('short', 'leave_others', 'no_recording') if k in C}); now['programs'] = hashlib.sha256(b''.join(open(f'{HERE}/{x}', 'rb').read() for x in ('run.py', 'analyse.py', 'device.py', 'viewers.mjs', 'tool.rs'))).hexdigest()
    if not os.path.exists(f): save(f, now); log('the rules are fixed from now on:', f); return
    if (old := json.load(open(f))) != now: raise Setup('the rules or programs were changed after the first counted run: ' + ', '.join(k for k in now if old.get(k) != now[k]))
def run(part, most):
    if part not in C['parts']: raise Setup(f"no part {part} in the settings")
    if C['parts'][part] != C['versions']: raise Setup(f"part {part} is for {C['parts'][part]}, but the settings say {C['versions']}")
    folder = f'{OUT}/{part}'; os.makedirs(folder, exist_ok=True); todo = [x for x in schedule() if not os.path.exists(f'{folder}/{x[0]}.json')]; bad = 0; log(f'part {part}: {len(todo)} runs to do'); check_versions()
    if todo: frozen()
    for slot, key, record in todo[:most]:
        while True:
            log(f'{slot}: {C["servers"][key]["name"]}' + (', recorded' if record else '')); t = f'{folder}/{slot}.files'; shutil.rmtree(t, ignore_errors=True); r = one(key, record, t)
            if not r['spoiled']: save(f'{folder}/{slot}.json', r); log('  counted'); bad = 0; break
            k = 1
            while os.path.exists(f'{folder}/{slot}.spoiled-{k}.json'): k += 1
            os.rename(t, f'{folder}/{slot}.spoiled-{k}.files'); save(f'{folder}/{slot}.spoiled-{k}.json', r); bad += 1; log('  not counted:', '; '.join(r['spoiled'])[:400])
            if bad >= 3: raise Setup('three spoiled runs in a row: look at the reasons first')
def check_versions():
    """The versions in the settings are what the results will say, so they are compared with what is installed"""
    if D.kind == 'laptop': return
    for k, s in C['servers'].items():
        m = re.search(r'versionName=(\S+)', D.sh(f"dumpsys package {s['package']}"))
        if not m or m[1] != C['versions'].get(s['package']): raise Setup(f"{s['package']} is version {m and m[1]}, the settings say {C['versions'].get(s['package'])}")
def runs(part):
    f = f'{OUT}/{part}'; return [json.load(open(f'{f}/{s}.json')) for s, _, _ in schedule() if os.path.exists(f'{f}/{s}.json')], sum('.spoiled-' in x and x.endswith('.json') for x in (os.listdir(f) if os.path.isdir(f) else []))

# ---- results
def flat(x, at=''):
    if isinstance(x, bool): return {}
    if isinstance(x, (int, float)): return {at: x}
    if isinstance(x, dict): return {a: b for k, v in x.items() for a, b in flat(v, f'{at} / {k}' if at else str(k)).items() if k not in ('at', 'seconds', 'bits_each')}
    if isinstance(x, list): return {a: b for v in x if isinstance(v, dict) and 'viewers' in v for a, b in flat({k: (max(y) if isinstance(y, list) and y else y) for k, y in v.items() if k != 'viewers'}, f"{at} / {int(v['viewers'])}").items()}
    return {}
MORE_IS_BETTER = re.compile(r'free_mb|most_viewers|most_mb_s|most_without_pause|share_of_wifi|least_ahead|shown| mb_s')
ENOUGH = 6 # counted runs of each server in a table. With fewer, two equal servers can look different by chance.
CONDITIONS = re.compile(r'^wifi|baseline|Speed of the Wi-Fi|laptop_cpu|/ bytes$') # not a merit of a server: these should be alike
def summary(part):
    all_, spoiled = runs(part); a, b = C['order']; out = [f"# Part {part}\n", f"Versions: {json.dumps(C['parts'][part])}. Counted runs: {len(all_)}. Spoiled and done again: {spoiled}.\n", f'Middle (lowest to highest). "No clear difference": the two ranges overlap. A better or less is only said with {ENOUGH} counted runs of each server.\n']
    for rec in (False, True):
        v = {k: {} for k in (a, b)}
        for r in all_:
            if r['recording'] == rec:
                for k, x in flat(r['numbers']).items(): v[r['server']].setdefault(k, []).append(x)
        if not v[a] or not v[b]: continue
        out += [f"\n## {'With' if rec else 'Without'} screen recording\n", '| | ' + ' | '.join(f"{C['servers'][k]['name']}, {sum(r['recording'] == rec and r['server'] == k for r in all_)} runs" for k in (a, b)) + ' | |', '| --- | ---: | ---: | --- |']
        def say(x): x = sorted(x); h = len(x) // 2; m = x[h] if len(x) % 2 else (x[h - 1] + x[h]) / 2; return m, f'{m:g} ({x[0]:g} to {x[-1]:g})' if len(x) > 1 else f'{m:g}'
        base = [v[k].get('use / Nothing runs (baseline) / whole_cpu_percent') for k in (a, b)]; same_base = all(base) and not (max(base[0]) < min(base[1]) or max(base[1]) < min(base[0]))
        for k in dict.fromkeys([*v[a], *v[b]]):
            x, y = v[a].get(k), v[b].get(k)
            if not x or not y: out.append(f"| {k} | {say(x)[1] if x else '–'} | {say(y)[1] if y else '–'} | only one of them |"); continue
            (m, s), (o, t) = say(x), say(y); apart = max(x) < min(y) or max(y) < min(x); up = bool(MORE_IS_BETTER.search(k)); w = C['servers'][a if (m > o) == up else b]['name']
            if min(len(x), len(y)) < ENOUGH: note = f'too few runs ({min(len(x), len(y))} of {ENOUGH})'
            elif not same_base and re.search(r'whole_cpu|more_than_baseline / cpu', k) and not CONDITIONS.search(k): note = 'cannot be compared: the baselines are not alike'
            else: note = ('alike' if not apart else 'NOT ALIKE: see why') if CONDITIONS.search(k) else 'no clear difference' if not apart else f"{w} {max(m, o) / min(m, o):.3g} times {'more' if up else 'less'}" if min(m, o) > 0 else f'{w} better'
            out.append(f'| {k} | {s} | {t} | {note} |')
    f = f'{OUT}/{part}/summary.md'; open(f, 'w').write('\n'.join(out) + '\n'); print('\n'.join(out)); log('written to', f)

# ---- done once
def extra(what, key, minutes):
    server = Server(key) if key != 'none' else None; s = D.state(); folder = f'{OUT}/extra/{what}-{key}-{time.strftime("%m%d-%H%M")}'; os.makedirs(folder); r = {'test': what, 'server': key, 'when': time.strftime('%Y-%m-%d %H:%M:%S'), 'versions': C['versions'], 'before': s, 'numbers': {}, 'spoiled': []}; n = r['numbers']
    if what == 'battery' and s['charging'] and D.kind == 'phone': raise Setup('take the charger off first')
    if D.kind == 'phone' and C.get('own_app') and D.running(C['own_app']): raise Setup("the owner's own server is running")
    for k in C['servers']: D.stop(C['servers'][k])
    D.clear(); w = Watch(server, folder, False)
    try:
        r['quiet'] = quiet(w)
        if server: D.start(server.s); wait_up(server); server.right_one(); settle(server); w.look('start'); film, q = questions(server); D.home(); time.sleep(T['settle'])
        if what == 'battery':
            D.sh('input keyevent KEYCODE_SLEEP') if D.kind == 'phone' else None
            with w.phase('At rest'): time.sleep(minutes * 60)
            if server:
                with w.phase('Serving one film'): o = subprocess.run([LOCAL, 'stream', f"{C['address']}:{server.s['port']}", f'/Videos/{film}/stream?static=true&mediaSourceId={film}', '1', str(minutes * 60), str(C['battery_bits'] / 8)], capture_output=True, text=True, env={**os.environ, 'BENCH_TOKEN': server.token}).stdout.split(); n['film'] = dict(zip(o[::2], map(float, o[1::2])))
        elif what == 'convert':
            film = next((x['Id'] for x in server.films() if x['Name'] == C['convert_film']), None)
            if not film: raise Invalid(f"{C['convert_film']} is not in the library")
            n['viewers'] = viewers(w, server, film, 'Transcode', True)
        elif what == 'many':
            with w.phase('Pages on the device itself'): n['pages'] = pages(w, server, q, 'phone')
            n['memory'] = w.look('after')
        else: raise Setup('battery, convert or many')
        r['after'] = D.state()
    except Invalid as e: r['spoiled'].append(str(e))
    finally: w.end(); [D.stop(C['servers'][k]) for k in C['servers']]
    m = w.is_server(); n['use'] = {k: analyse.window(w.rows, *v, m) for k, v in w.windows.items()}
    if what == 'battery': n['current'] = {k: {'raw_average': round(sum(x['ma'] for x in y) / len(y), 1), 'volt': round(sum(x['uv'] for x in y) / len(y) / 1e6, 3)} for k, (a, b) in w.windows.items() if (y := [x for x in w.rows if a <= x['up'] <= b])}
    if what == 'battery' and D.kind == 'phone' and not all(x['raw_average'] for x in n['current'].values()): r['spoiled'].append('the phone does not tell its battery current')
    r['windows'] = w.windows
    if w.windows: r['spoiled'] += [f'{k} used more than allowed for {v} s' for k, v in analyse.disturbers(w.rows, min(v[0] for v in w.windows.values()), max(v[1] for v in w.windows.values()), m, R).items()]
    save(f'{folder}/result.json', r); print(json.dumps({'numbers': n, 'spoiled': r['spoiled']}, indent=1)); log('written to', folder)
def wait_up(server):
    end = time.time() + T['start_at_most']
    while True:
        # A server may answer while it is still loading, and then close that door again: only a sign-in counts
        if server.up():
            try: server.sign_in(); return
            except urllib.error.HTTPError as e:
                if e.code < 500: raise
            except (OSError, ValueError, KeyError, TypeError): pass
        if time.time() > end: raise Setup(f"{server.s['name']} does not start")
        time.sleep(0.5)

# ---- before and after
def check():
    for x in (LOCAL, f'{TOOL}/{D.tool}'):
        if not os.path.exists(x): raise Setup(f'{x} is missing: run build-tool.sh')
    log('device:', D.state()); lists = {}
    for k in C['servers']: D.stop(C['servers'][k])
    for k in C['servers']:
        s = Server(k); D.start(s.s); wait_up(s); time.sleep(2); v = s.right_one(); lists[k] = sorted((x['Name'], round((x.get('RunTimeTicks') or 0) / 1e7)) for x in s.films()); log(s.s['name'], 'version', v, '| films', len(lists[k]), '| works on:', s.busy() or 'nothing', '| programs', D.memory(D.server_pids(s.s))); D.stop(s.s)
    a, b = lists.values()
    if len(a) != len(b) or any(x[0] != y[0] or abs(x[1] - y[1]) > 2 for x, y in zip(a, b)): raise Setup('the two libraries are not the same')
    log('both have the same films'); check_versions()
def own_server_free():
    """Nobody may be watching on the owner's own server when it is stopped"""
    u, pw = os.environ.get('OWN_USER'), os.environ.get('OWN_PW'); base = f"http://{C['address']}:{C['own_port']}"
    if not u or not pw: raise Setup('OWN_USER and OWN_PW are needed, to see that nobody is watching')
    h = {'Content-Type': 'application/json', 'Authorization': 'MediaBrowser Client="Bench", Device="Bench", DeviceId="bench-own", Version="2"'}
    def ask(m, p, b=None):
        with urllib.request.urlopen(urllib.request.Request(base + p, method=m, data=json.dumps(b).encode() if b else None, headers=h), timeout=15) as r: d = r.read(); return json.loads(d) if d else None
    h['Authorization'] += f''', Token="{ask('POST', '/Users/AuthenticateByName', {'Username': u, 'Pw': pw})['AccessToken']}"'''; n = sum(bool(x.get('NowPlayingItem')) for x in ask('GET', '/Sessions')); ask('POST', '/Sessions/Logout', {})
    if n: raise Setup(f"{n} are watching on the owner's own server: not stopped")
def prepare():
    f = f'{OUT}/settings-before.json'; own = bool(D.kind == 'phone' and C.get('own_app') and D.running(C['own_app']))
    if own and '--stop-own' not in sys.argv: raise Setup("the owner's own server is running. Tell them first, then: prepare --stop-own")
    if own: own_server_free()
    if not os.path.exists(f): save(f, {'settings': D.settings(), 'own_app_ran': own}); log('the settings of the phone are kept in', f)
    if own: D.sh(f"am force-stop {C['own_app']}"); log("the owner's own server is stopped; restore starts it again")
    D.quiet_settings(); log('ready')
def restore():
    f = f'{OUT}/settings-before.json'
    if not os.path.exists(f): log('nothing to put back'); return
    o = json.load(open(f)); left = D.restore(o['settings']); [D.stop(s) for s in C['servers'].values() if D.kind != 'phone' or D.sh(f"pm path {s['package']}").strip()]; D.sh(f'rm -rf {D.tmp}') if D.kind == 'phone' else None
    if o['own_app_ran']: D.show({'package': C['own_app']}); log("the owner's own server is started again: look that it answers")
    if left: raise Setup(f'not as before: {left}. The old values stay in {f}')
    os.rename(f, f"{OUT}/settings-restored-{time.strftime('%m%d-%H%M')}.json"); log('all settings are as they were')

def main():
    signal.signal(signal.SIGTERM, lambda *_: sys.exit('told to stop'))
    a = [x for x in sys.argv[2:] if not x.startswith('--')]; what = a[0] if a else ''
    if what in ('run', 'trial', 'extra', 'check'): # so that the laptop does not fall asleep in the middle
        if 'BENCH_AWAKE' not in os.environ and shutil.which('systemd-inhibit'): os.execvpe('systemd-inhibit', ['systemd-inhibit', '--what=idle:sleep', '--why=Benchmark', sys.executable, *sys.argv], {**os.environ, 'BENCH_AWAKE': '1'})
    if what in ('run', 'trial', 'extra', 'check', 'prepare', 'restore'):
        global LOCK; LOCK = open(f'{OUT}/lock', 'w')
        try: fcntl.flock(LOCK, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError: raise Setup('this program is running already')
    if what == 'check': check()
    elif what == 'prepare': prepare()
    elif what == 'restore': restore()
    elif what == 'trial':
        R.update(C.get('trial_rules', {})) # a trial tests the program, not the servers: it may run on a warm phone
        f = f"{OUT}/trial/{a[1]}-{time.strftime('%m%d-%H%M%S')}"; os.makedirs(f); r = one(a[1], '--record' in sys.argv, f); save(f'{f}/result.json', r); print(json.dumps({k: r[k] for k in ('quiet', 'busiest', 'after', 'spoiled') if k in r}, indent=1)); log('TRIAL ' + ('FAILED' if r['spoiled'] else 'is complete, every number is there'), f); sys.exit(bool(r['spoiled']))
    elif what == 'run': run(a[1], int(a[2]) if len(a) > 2 else 999)
    elif what == 'status': d, s = runs(a[1]); left = [x[0] for x in schedule() if not os.path.exists(f'{OUT}/{a[1]}/{x[0]}.json')]; print(f'{len(d)} counted, {s} spoiled, {len(left)} to do; next: {left[0] if left else "nothing"}')
    elif what == 'summary': summary(a[1])
    elif what == 'extra': extra(a[1], a[2], float(a[3]) if len(a) > 3 else 30)
    else: sys.exit(__doc__)
if __name__ == '__main__':
    try: main()
    except Setup as e: log('STOPPED:', e); sys.exit(2)
