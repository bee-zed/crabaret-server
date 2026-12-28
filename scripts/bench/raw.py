"""Writes the raw results as tables. usage: raw.py <folder with crabaret-*.json and jellyfin-*.json>"""
import json, re, sys
D = sys.argv[1]
for phone, name in (('s20fe', 'Galaxy S20 FE'), ('a20', 'Galaxy A20e')):
    c, j = (json.load(open(f'{D}/{x}-{phone}.json')) for x in ('crabaret', 'jellyfin'))
    print(f'#### Raw data: {name}\nMeasured {c["when"]} (Crabaret) and {j["when"]} (Jellyfin). Times in milliseconds.\n')
    print('| Request | Crabaret: middle | 95 of 100 | slowest | bytes | Jellyfin: middle | 95 of 100 | slowest | bytes |\n| --- |' + ' ---: |' * 8)
    for k, a in c['requests'].items():
        b = j['requests'][k]; print(f'| {k[0].upper() + k[1:]} | ' + ' | '.join(f'{x[y]:,}' if y == 'bytes' else str(x[y]) for x in (a, b) for y in ('p50_ms', 'p95_ms', 'max_ms', 'bytes')) + ' |')
    def s(o, k, n): return re.search(n + r' ([\d.]+)', o['stream'][k]['result']).group(1)
    one, ten = 'one, as fast as possible', '10 viewers at 8 Mbit/s'
    rows = [('Memory, app closed', 'MB', lambda o: o['ram_idle_mb']), ('Memory after the requests', 'MB', lambda o: o['ram_after_requests_mb']), ('Memory with 10 simulated viewers', 'MB', lambda o: o['stream'][ten]['ram_mb']),
        ('Processor when idle', '% of one core', lambda o: o['cpu_idle_percent']), ('Processor time per request', 'ms', lambda o: o['cpu_ms_per_request']), ('One viewer, as fast as possible', 'MB/s', lambda o: s(o, one, 'MB/s')), ('One viewer: first byte after', 'ms', lambda o: s(o, one, 'first byte ms')),
        ('One viewer: processor time per GB', 's', lambda o: o['stream'][one]['cpu_s_per_gb']), ('10 simulated viewers: slowest first byte', 'ms', lambda o: s(o, ten, 'first byte ms')), ('10 simulated viewers: furthest behind', 's', lambda o: s(o, ten, 'most behind s')), ('10 simulated viewers: processor time per GB', 's', lambda o: o['stream'][ten]['cpu_s_per_gb']),
        ('Processes', '', lambda o: o['processes']), ('App size', 'MB', lambda o: o['apk_mb']), ('Battery temperature at the end', '°C', lambda o: o['temperature_c'])]
    print('\n| | Unit | Crabaret | Jellyfin in HomeDroid |\n| --- | --- | ---: | ---: |')
    for n, u, f in rows: print(f'| {n} | {u} | {f(c)} | {f(j)} |')
    print('\nMemory by program: ' + '; '.join(f'{w}: ' + ', '.join(f'`{k}` {v} MB' for k, v in o['ram_by_program_mb'].items()) for w, o in (('Crabaret', c), ('Jellyfin', j))) + '.\n')
