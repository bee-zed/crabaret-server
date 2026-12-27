#!/usr/bin/env python3
"""First-time setup of a fresh Jellyfin for the benchmark: one user, one film library with our test films, nothing else.
usage: BENCH_PW=... setup-jellyfin.py <base address> <user> <folder of our test films as Jellyfin sees it>
Stops if the server was set up before, so that it can never change somebody's own server."""
import json, os, sys, time, urllib.request, urllib.parse, urllib.error
B, U, F = sys.argv[1:4]; tok = ''
def ask(m, p, b=None):
    a = 'MediaBrowser Client="Bench", Device="Bench", DeviceId="bench", Version="1"' + (f', Token="{tok}"' if tok else '')
    q = urllib.request.Request(B + p, method=m, data=None if b is None else json.dumps(b).encode(), headers={'Content-Type': 'application/json', 'Authorization': a})
    with urllib.request.urlopen(q, timeout=60) as r: d = r.read(); return json.loads(d) if d else None
i = ask('GET', '/System/Info/Public'); print(i['ProductName'], i['Version'])
if i['StartupWizardCompleted']: sys.exit('this server is set up already: nothing changed')
ask('POST', '/Startup/Configuration', {'UICulture': 'en-US', 'MetadataCountryCode': 'US', 'PreferredMetadataLanguage': 'en'})
ask('GET', '/Startup/User'); ask('POST', '/Startup/User', {'Name': U, 'Password': os.environ['BENCH_PW']})
ask('POST', '/Startup/RemoteAccess', {'EnableRemoteAccess': True, 'EnableAutomaticPortMapping': False}); ask('POST', '/Startup/Complete')
tok = ask('POST', '/Users/AuthenticateByName', {'Username': U, 'Pw': os.environ['BENCH_PW']})['AccessToken']
ask('POST', '/Library/VirtualFolders?' + urllib.parse.urlencode({'name': 'Crabaret Test', 'collectionType': 'movies', 'refreshLibrary': 'true'}), {'LibraryOptions': {'EnableInternetProviders': False, 'PathInfos': [{'Path': F}]}})
for _ in range(60):
    n = ask('GET', '/Items/Counts')['MovieCount']
    if n >= 2: break
    time.sleep(2)
print('films found:', n); ask('POST', '/Sessions/Logout')
