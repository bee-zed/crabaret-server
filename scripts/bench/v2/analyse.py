"""Turns the list of what every process used, one line a second, into numbers for the parts of a run."""
import gzip, re
OWN_TOOLS = re.compile(r'^(tool-\w+|tool|screenrecord|adbd|sh|tail|monkey|dumpsys|uiautomator|cat|app_process|cmd|ps|sleep|setsid|nohup|input|am|pm)$')
# Android's own programs that work in the background now and then, and would disturb
ANDROID_WORK = re.compile(r'dex2oat|update_engine|artd|installd|fsck|e2fsck')

def read(file):
    rows = []
    for l in (gzip.open if file.endswith('.gz') else open)(file, 'rt', errors='replace'):
        f = l.rstrip('\n').split('\t')
        if len(f) != 9: continue # the last line may be cut off
        procs = [(int(a), int(b), int(c), int(d), int(e), n) for a, b, c, d, e, n in (p.split(':', 5) for p in f[8].split('|') if p)]
        rows.append({'up': float(f[0]), 'busy': int(f[1]), 'all': int(f[2]), 'free': int(f[3]) / 1024, 'ma': int(f[5]), 'uv': int(f[6]), 'heat': int(f[7]) / 10, 'procs': procs})
    return rows

def mine(uid, pids, by_pid):
    """Which processes are the server: those of its user id, and the ones that draw its pages. On a laptop only by number."""
    return lambda p: p[0] in pids or p[2] in pids if by_pid else p[1] == uid or p[0] in pids

SHORTEST = 5 # seconds. A shorter part shares its samples with the parts next to it.
def window(rows, a, b, is_server, alone=False):
    """Everything between two moments of the phone's own clock. `alone`: the server does nothing before and hardly anything after, so its own use is right even for a short part."""
    first = max((i for i, r in enumerate(rows) if r['up'] <= a + 0.5), default=None); last = min((i for i, r in enumerate(rows) if r['up'] >= b - 0.5), default=None)
    if first is None or last is None: return None
    inside = range(first + 1, max(last, first + 1) + 1)
    if inside[-1] >= len(rows): return None
    f, l = rows[inside[0] - 1], rows[inside[-1]]; secs = l['up'] - f['up']; own = sum(p[3] for i in inside for p in rows[i]['procs'] if is_server(p)) / 100
    if b - a < SHORTEST: return {'note': 'too short to measure', **({'server_cpu_s': round(own, 2)} if alone else {})}
    return {'seconds': round(secs, 1), 'whole_cpu_percent': round((l['busy'] - f['busy']) * 100 / max(1, l['all'] - f['all']), 2), 'server_cpu_s': round(own, 2), 'server_cpu_core_percent': round(own * 100 / secs, 2),
            'free_mb': round(sum(rows[i]['free'] for i in inside) / len(inside)), 'server_rss_mb': round(max(sum(p[4] for p in rows[i]['procs'] if is_server(p)) for i in inside) / 1024, 1)}

def disturbers(rows, a, b, is_server, rules):
    """Other programs that took more than `percent` of the whole processor for longer than `seconds` in a row"""
    allowed = re.compile('|'.join(rules['allowed']) or r'^$'); run, bad = {}, {}
    for i, r in enumerate(rows):
        if not i or not a <= r['up'] <= b: continue
        whole = max(1, r['all'] - rows[i - 1]['all']); now = {}
        for p in r['procs']:
            name = p[5]
            if is_server(p) or OWN_TOOLS.match(name) or allowed.search(name): continue
            # Below 10000 are Android's own programs
            if p[1] % 100000 < 10000 and not ANDROID_WORK.search(name): continue
            now[name] = now.get(name, 0) + p[3] * 100 / whole
        run = {n: run.get(n, 0) + 1 for n, u in now.items() if u > rules['percent']}
        for n, k in run.items():
            if k > rules['seconds']: bad[n] = max(bad.get(n, 0), k)
    return bad

def busiest(rows, a, b, is_server, n=8):
    t = {}
    for r in rows:
        if a <= r['up'] <= b:
            for p in r['procs']:
                k = ('server: ' if is_server(p) else '') + p[5]; t[k] = t.get(k, 0) + p[3] / 100
    return {k: round(v, 1) for k, v in sorted(t.items(), key=lambda x: -x[1])[:n]}
