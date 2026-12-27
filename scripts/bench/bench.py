#!/usr/bin/env python3
"""Measures one media server on a phone; the same steps for Crabaret and Jellyfin. About a minute.
usage: BENCH_PW=... bench.py <label> <adb serial> <app package> <port> <user> <film name to stream> [--start]
Requests are made on the phone itself, so Wi-Fi does not blur them. Titles of the library are never printed or saved.
--start also stops the app and times its start (only when nobody is watching)."""
import json, os, re, subprocess, sys, time, urllib.request
label, S, pkg, port, user, film = sys.argv[1:7]; here = os.path.dirname(os.path.abspath(__file__)); T = '/data/local/tmp/bench'
def sh(c, t=100): return subprocess.run(['adb', '-s', S, 'shell', c], capture_output=True, text=True, timeout=t).stdout
ip = os.environ.get('BENCH_IP') or S.split(':')[0]; base = f'http://{ip}:{port}'; token = ''
def ask(m, p, b=None):
    q = urllib.request.Request(base + p, method=m, data=None if b is None else json.dumps(b).encode(), headers={'Content-Type': 'application/json', 'Authorization': f'MediaBrowser Client="Bench", Device="Bench", DeviceId="bench", Version="1", Token="{token}"'})
    with urllib.request.urlopen(q, timeout=30) as r: d = r.read(); return json.loads(d) if d else None
uid = re.search(r'(?:userId|appId)=(\d+)', sh(f'dumpsys package {pkg}')).group(1)
def pids(): return [l.split()[0] for l in sh(f"ps -A -o PID,UID | awk '$2=={uid}'").splitlines()]
def cpu():
    # Seconds of processor time of everything the app runs, from its start
    o = sh('for p in ' + ' '.join(pids()) + '; do cat /proc/$p/stat; done 2>/dev/null'); return sum(sum(map(int, l.rsplit(')', 1)[1].split()[11:13])) for l in o.splitlines()) / 100
def ram(each=False):
    # Memory really taken, with what was pressed out to swap; shared parts are split between those who share them
    n, part = 0, {}
    for p in pids():
        m = re.search(r'TOTAL PSS:\s+(\d+)', sh(f'dumpsys meminfo {p}')) or re.search(r'^\s*TOTAL\s+(\d+)', sh(f'dumpsys meminfo {p}'), re.M); k = int(m.group(1)) if m else 0; n += k; w = sh(f'ps -o NAME= -p {p}').strip(); part[w] = round(part.get(w, 0) + k / 1024, 1)
    return part if each else round(n / 1024, 1)
def clear():
    # Before each test: everything that waits in the background is ended, the server under test goes on. Files in memory are not dropped (that needs root).
    sh('input keyevent KEYCODE_HOME'); [sh('am kill-all') for _ in range(2)]; time.sleep(2)
    return int(re.search(r'MemAvailable:\s+(\d+)', sh('cat /proc/meminfo')).group(1)) // 1024
LIST = os.environ.get('BENCH_LIST', '50'); ROUNDS = int(os.environ.get('BENCH_ROUNDS', '100'))
out = {'label': label, 'when': time.strftime('%Y-%m-%d %H:%M'), 'phone': sh('getprop ro.product.model').strip()}
out['free_memory_before_mb'] = {'start': clear()}
if '--start' in sys.argv:
    sh(f'am force-stop {pkg}'); time.sleep(2)
    sh(f'monkey -p {pkg} -c android.intent.category.LAUNCHER 1'); t = time.time()
    while time.time() - t < 90:
        try: ask('GET', '/System/Info/Public'); break
        except Exception: time.sleep(0.05)
    out['ready_after_s'] = round(time.time() - t, 2); time.sleep(8)
out['ram_screen_open_mb'] = ram() if '--start' in sys.argv else None
sh('input keyevent KEYCODE_HOME'); out['free_memory_before_mb']['idle'] = clear(); time.sleep(8); out['processes'] = len(pids()); out['ram_idle_mb'] = ram(); out['ram_by_program_mb'] = ram(True)
a, t = cpu(), time.time(); time.sleep(10); out['cpu_idle_percent'] = round((cpu() - a) / (time.time() - t) * 100, 2)
r = ask('POST', '/Users/AuthenticateByName', {'Username': user, 'Pw': os.environ['BENCH_PW']}); token, me = r['AccessToken'], r['User']['Id']
try:
    n = ask('GET', f'/Items/Counts'); out['library'] = {k: n[k] for k in ('MovieCount', 'EpisodeCount', 'SeriesCount')}
    f = ask('GET', f'/Items?userId={me}&recursive=true&includeItemTypes=Movie&searchTerm={urllib.request.quote(film)}')['Items']
    if not f: sys.exit('the test film is not in the library of this server')
    f = f[0]['Id']; img = f'/Items/{f}/Images/Primary?fillWidth=300&quality=90'
    views = ask('GET', f'/UserViews?userId={me}')['Items']; v = views[0]['Id']
    todo = [('server information', 'GET', '/System/Info/Public'), ('libraries', 'GET', f'/UserViews?userId={me}'), ('home: continue watching', 'GET', f'/UserItems/Resume?userId={me}&limit=12&mediaTypes=Video'),
        ('home: newest', 'GET', f'/Items/Latest?userId={me}&parentId={v}&limit=16'), (f'list of {LIST} films', 'GET', f'/Items?userId={me}&recursive=true&includeItemTypes=Movie&sortBy=SortName&limit={LIST}&fields=PrimaryImageAspectRatio,Overview'),
        ('search', 'GET', f'/Items?userId={me}&recursive=true&searchTerm=a&limit=24'), ('one film', 'GET', f'/Items/{f}?userId={me}'), ('ready to play', 'POST', f'/Items/{f}/PlaybackInfo?userId={me}', '{}')]
    try: ask_img = urllib.request.urlopen(base + img, timeout=30).read(); todo.append(('poster', 'GET', img))
    except Exception: out['poster'] = 'the test film has none'
    open('/dev/shm/bench-list', 'w').write('\n'.join('\t'.join(x) for x in todo))
    sh(f'mkdir -p {T}')
    for x, y in ((f'{here}/hit-arm64', 'hit'), ('/dev/shm/bench-list', 'list')): subprocess.run(['adb', '-s', S, 'push', x, f'{T}/{y}'], capture_output=True, check=True)
    os.remove('/dev/shm/bench-list')
    out['free_memory_before_mb']['requests'] = clear(); a = cpu(); o = sh(f'{T}/hit 127.0.0.1:{port} {T}/list {ROUNDS} {token}', 170); out['cpu_ms_per_request'] = round((cpu() - a) * 1000 / (len(todo) * (ROUNDS + 3)), 2)
    out['requests'] = {q[0]: {'ok': q[1], 'bytes': int(q[3]), 'p50_ms': float(q[4]), 'p95_ms': float(q[5]), 'max_ms': float(q[6])} for q in (l.split('\t') for l in o.splitlines())}
    out['ram_after_requests_mb'] = ram(); url = f'/Videos/{f}/stream?static=true&mediaSourceId={f}'; out['stream'] = {}
    for name, n, secs, rate in (('one, as fast as possible', 1, 5, 0), ('10 viewers at 8 Mbit/s', 10, 12, 1_000_000)):
        out['free_memory_before_mb'][name] = clear(); a = cpu(); p = subprocess.Popen(['adb', '-s', S, 'shell', f"{T}/hit 127.0.0.1:{port} stream '{url}' {n} {secs} {rate} {token}"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        time.sleep(1 if rate == 0 else 3); m = ram() if rate else None; o = p.communicate()[0].strip(); g = re.search(r'bytes (\d+)', o)
        out['stream'][name] = {'result': o, 'cpu_s_per_gb': round((cpu() - a) / (int(g.group(1)) / 1e9), 2) if g else None, 'ram_mb': m}
finally:
    try: ask('POST', '/Sessions/Logout')
    finally: sh(f'rm -rf {T}')
out['apk_mb'] = round(sum(int(x) for x in sh(f"pm path {pkg} | cut -d: -f2 | xargs stat -c %s").split()) / 1e6, 1)
out['temperature_c'] = int(re.search(r'temperature: (\d+)', sh('dumpsys battery')).group(1)) / 10
json.dump(out, open(f'{here}/{label}.json', 'w'), indent=1); print(json.dumps(out, indent=1))
