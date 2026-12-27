"""The machine the servers run on: a phone reached with adb, or this laptop (for part C and for trying the program)."""
import json, os, re, shlex, signal, subprocess, time

class Setup(Exception):
    """Something is not as it must be. Nothing was measured, and nothing is counted."""

class Phone:
    kind = 'phone'; tool = 'tool-arm64'; tmp = '/data/local/tmp/bench2'
    def __init__(self, number): self.number, self.serial, self.lost = number, None, 0
    def find(self, seconds=90):
        """The phone with this serial number, and no other one, whatever name adb gives it today. Wireless debugging changes its port when it comes back."""
        end = time.time() + seconds; adb = lambda *a: subprocess.run(['adb', *a], capture_output=True, text=True, timeout=20).stdout
        while True:
            try:
                for l in adb('devices').splitlines()[1:]:
                    name, _, state = l.partition('\t')
                    if state == 'device' and adb('-s', name, 'shell', 'getprop ro.serialno').strip() == self.number: self.serial = name; return
                if m := re.search(re.escape(self.number) + r'\S*\s+_adb-tls-connect\S*\s+(\S+:\d+)', adb('mdns', 'services')): adb('connect', m[1])
            except subprocess.TimeoutExpired: pass
            if time.time() > end: raise Setup(f'the phone {self.number} is not connected')
            time.sleep(2)
    def _adb(self, *a, t=60):
        if not self.serial: self.find()
        for again in (True, False):
            r = subprocess.run(['adb', '-s', self.serial, *a], capture_output=True, text=True, timeout=t)
            if not (r.returncode and 'device' in r.stderr and ('not found' in r.stderr or 'offline' in r.stderr)): return r
            if again: self.lost += 1; self.find()
        raise Setup('the phone is not connected: ' + r.stderr.strip())
    def sh(self, c, t=60): return self._adb('shell', c, t=t).stdout
    def push(self, a, b):
        if self._adb('push', a, b, t=120).returncode: raise Setup(f'could not copy {a}')
    def pull(self, a, b):
        if self._adb('pull', a, b, t=600).returncode: raise Setup(f'could not fetch {a}')
    def leftovers(self): self.sh("pkill -f 'bench2/[t]ool'; pkill -INT screenrecord") # of a run that was cut off
    def background(self, c): self.sh(f'nohup setsid sh -c {shlex.quote(c)} >/dev/null 2>&1 &')
    def follow(self, c): return subprocess.Popen(['adb', '-s', self.serial, 'shell', c], stdout=subprocess.PIPE, text=True)
    # ---- state
    def state(self):
        b = self.sh('for p in /sys/devices/system/cpu/cpufreq/policy*; do echo "limit $(cat $p/scaling_max_freq) $(cat $p/cpuinfo_max_freq)"; done; dumpsys battery; dumpsys thermalservice | grep "Thermal Status"; dumpsys window | grep -o -m1 "isKeyguardShowing=[a-z]*"; getprop ro.product.model; df -k /data | tail -1')
        n = lambda k: re.search(k, b)
        return {'model': (re.search(r'^(SM-\S+|[A-Z0-9-]{4,})$', b, re.M) or ['?'])[0], 'battery': int(n(r'level: (\d+)')[1]), 'charging': 'powered: true' in b, 'temperature': int(n(r'temperature: (\d+)')[1]) / 10,
                'thermal': int(n(r'Thermal Status: (\d+)')[1]) if n(r'Thermal Status: (\d+)') else None, 'locked': 'isKeyguardShowing=true' in b, 'speed_limit_percent': [round(int(x) * 100 / int(y)) for x, y in re.findall(r'^limit (\d+) (\d+)$', b, re.M)], 'free_gb': round(int(b.strip().splitlines()[-1].split()[3]) / 1e6, 1)}
    def uid(self, pkg):
        m = re.search(r'(?:userId|appId)=(\d+)', self.sh(f'dumpsys package {pkg}'))
        if not m: raise Setup(f'{pkg} is not installed')
        return int(m[1])
    def size_mb(self, s): return round(sum(int(x) for x in self.sh(f"pm path {s['package']} | cut -d: -f2 | xargs stat -c %s").split()) / 1e6, 1)
    def running(self, pkg): return self.uid(pkg) in {int(x) for x in self.sh('ps -A -o UID').split() if x.isdigit()}
    @staticmethod
    def renderers(dump, pkg):
        """Web pages inside an app are drawn by a process with a user id of its own. Android's list of services tells whose it is."""
        out = set()
        for block in re.split(r'(?=\* ServiceRecord\{)', dump):
            if re.match(r'\* ServiceRecord\{[^}]* ' + re.escape(pkg) + r'/\S*Sandboxed', block): out |= {int(x) for x in re.findall(r'(?:app|isolat\w+)=ProcessRecord\{\w+ (\d+):', block)}
        return out - {0}
    def server_pids(self, s):
        uid = self.uid(s['package']); own = {int(l.split()[0]) for l in self.sh('ps -A -o PID,UID').splitlines()[1:] if l.split()[1] == str(uid)}
        return own | self.renderers(self.sh(f"dumpsys activity services {s['package']}"), s['package'])
    def server_cpu(self, pids):
        """Seconds of processor time these programs have used since they began. For parts shorter than the once-a-second list can tell apart."""
        o = self.sh('cat ' + ' '.join(f'/proc/{p}/stat' for p in sorted(pids)) + ' 2>/dev/null'); return sum(sum(map(int, l.rsplit(')', 1)[1].split()[11:15])) for l in o.splitlines()) / 100
    def memory(self, pids):
        """Memory really taken (PSS and what was pressed out to swap), by program, in MB. Slow, so never inside a measured time."""
        out = {}
        for p in pids:
            d = self.sh(f'dumpsys meminfo {p}'); m = re.search(r'TOTAL PSS:\s+(\d+)', d) or re.search(r'^\s*TOTAL\s+(\d+)', d, re.M); name = self.sh(f'ps -o NAME= -p {p}').strip().split(':')[0]
            if m and name: out[name] = round(out.get(name, 0) + int(m[1]) / 1024, 1)
        return out
    def stop(self, s):
        self.sh(f"am force-stop {s['package']}"); time.sleep(1)
        if self.running(s['package']): raise Setup(f"{s['package']} does not stop")
    def tap(self, text):
        x = self.sh('uiautomator dump /sdcard/bench-u.xml >/dev/null 2>&1; cat /sdcard/bench-u.xml; rm -f /sdcard/bench-u.xml')
        for m in re.finditer(r'<node [^>]*>', x):
            g = lambda k: (re.search(' ' + k + '="([^"]*)"', m[0]) or ['', ''])[1]
            if text in (g('text'), g('content-desc')): b = list(map(int, re.findall(r'\d+', g('bounds')))); return (b[0] + b[2]) // 2, (b[1] + b[3]) // 2
    def start(self, s):
        """Does the steps from the settings. Returns when the clock was started: at the step with "timer", or else the first."""
        began = None
        for i, x in enumerate(s['start']):
            if x['do'] == 'launch': go = f"monkey -p {s['package']} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1"
            elif x['do'] == 'tap':
                end = time.time() + x.get('wait', 30); at = None
                while not at and time.time() < end: at = self.tap(x['text'])
                if not at:
                    if x.get('optional'): continue
                    raise Setup(f"no button \"{x['text']}\" on the screen")
                go = f'input tap {at[0]} {at[1]}'
            elif x['do'] == 'wait': time.sleep(x['s']); continue
            else: go = x['command']
            t = time.time(); self.sh(go)
            if x.get('timer') or began is None and not any(y.get('timer') for y in s['start']): began = t
        return began
    def show(self, s): self.sh(f"monkey -p {s['package']} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1")
    def home(self): self.sh('input keyevent KEYCODE_HOME')
    def clear(self): self.home(); self.sh('am kill-all; am kill-all')
    # ---- settings that are changed for the tests, and put back
    KEYS = [('global', 'stay_on_while_plugged_in'), ('system', 'screen_off_timeout'), ('system', 'screen_brightness_mode'), ('system', 'screen_brightness'), ('global', 'zen_mode')]
    def settings(self): return {f'{a}/{k}': self.sh(f'settings get {a} {k}').strip() for a, k in self.KEYS}
    def quiet_settings(self): self.sh('settings put global stay_on_while_plugged_in 7; settings put system screen_brightness_mode 0; settings put system screen_brightness 60') # never Do Not Disturb: the owner would miss calls
    def restore(self, old):
        for k, v in old.items():
            a, k = k.split('/')
            if k == 'zen_mode': self.sh(f"cmd notification set_dnd {({'0': 'off', '1': 'priority', '2': 'none', '3': 'alarms'}).get(v, 'off')}")
            else: self.sh(f'settings delete {a} {k}' if v == 'null' else f'settings put {a} {k} {v}')
        if old.get('system/screen_brightness', 'null') != 'null': time.sleep(2); self.sh(f"settings put system screen_brightness {old['system/screen_brightness']}"); time.sleep(1) # changing to automatic writes its own value a moment later
        return {k: v for k, v in self.settings().items() if v != old.get(k)}

class Laptop:
    """Servers here are commands: { "start": [{"do": "shell", "command": ..}], "stop": .., "pid_file": .. }"""
    kind = 'laptop'; tool = 'tool-linux'
    def __init__(self, tmp): self.tmp = tmp
    def sh(self, c, t=60): return subprocess.run(['sh', '-c', c], capture_output=True, text=True, timeout=t).stdout
    def push(self, a, b): subprocess.run(['cp', a, b], check=True)
    def pull(self, a, b): subprocess.run(['cp', a, b], check=True)
    def leftovers(self): self.sh(f"pkill -f '{self.tmp}/[t]ool'")
    def background(self, c): subprocess.Popen(['setsid', 'sh', '-c', c], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)
    def follow(self, c): return subprocess.Popen(['sh', '-c', 'exec ' + c], stdout=subprocess.PIPE, text=True)
    def state(self):
        heat = [int(open(f'/sys/class/thermal/{z}/temp').read()) / 1000 for z in os.listdir('/sys/class/thermal') if z.startswith('thermal_zone') and open(f'/sys/class/thermal/{z}/type').read().strip() == 'x86_pkg_temp']
        ac = [open(f'/sys/class/power_supply/{x}/online').read().strip() for x in os.listdir('/sys/class/power_supply') if os.path.exists(f'/sys/class/power_supply/{x}/online')]; s = os.statvfs(self.tmp)
        return {'model': os.uname().nodename and 'laptop', 'battery': 100, 'charging': '1' in ac, 'temperature': max(heat, default=0), 'thermal': 0, 'locked': False, 'free_gb': round(s.f_bavail * s.f_frsize / 1e9, 1)}
    def uid(self, pkg): return os.getuid()
    def size_mb(self, s): return round(int(self.sh(f"du -sbL {shlex.quote(s['program'])}").split()[0]) / 1e6, 1)
    def running(self, pkg): return False
    def server_pids(self, s):
        try: want = {int(open(os.path.expanduser(s['pid_file'])).read())}
        except (OSError, ValueError): return set()
        rows = [tuple(map(int, l.split())) for l in self.sh('ps -A -o pid=,ppid=').splitlines()]
        for _ in range(6): want |= {p for p, q in rows if q in want}
        return want & {p for p, _ in rows}
    server_cpu = Phone.server_cpu
    def memory(self, pids):
        out = {}
        for p in pids:
            try: t = open(f'/proc/{p}/smaps_rollup').read(); n = open(f'/proc/{p}/comm').read().strip()
            except OSError: continue
            out[n] = round(out.get(n, 0) + sum(int(x) for x in re.findall(r'^(?:Pss|SwapPss):\s+(\d+)', t, re.M)) / 1024, 1)
        return out
    def stop(self, s):
        self.sh(s['stop'])
        for _ in range(50):
            if not self.server_pids(s): return
            time.sleep(0.1)
        raise Setup('the server does not stop')
    def start(self, s): t = time.time(); [self.sh(x['command']) for x in s['start']]; return t
    def show(self, s): pass
    def home(self): pass
    def clear(self): pass
    def settings(self): return {}
    def quiet_settings(self): pass
    def restore(self, old): return {}
