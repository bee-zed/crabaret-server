// The list filters of a library's and a folder's page that ask for 3D, a video type, trailers, extras and themes, asked of a running server.
// usage: check-filters.mjs <server program> <folder to work in> <free port>
// It makes a few files of one byte in a new folder of its own there, and removes that. Everything stays on 127.0.0.1.
import { spawn } from 'node:child_process'; import fs from 'node:fs'; import path from 'node:path';
process.env.UPDATE_FILE ??= 'http://127.0.0.1:9/'; // tests ask GitHub nothing
const [, , PROGRAM, WORK, PORT] = process.argv, rest = ms => new Promise(z => setTimeout(z, ms)), port = Number(PORT), U = `http://127.0.0.1:${port}`, TOKEN = 'test-token-0123456789';
let bad = 0, good = 0; const is = (n, a, b) => { const ok = JSON.stringify(a) === JSON.stringify(b); if (ok) good++; else bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : `got ${JSON.stringify(a)?.slice(0, 600)} wanted ${JSON.stringify(b)?.slice(0, 600)}`); };
fs.mkdirSync(WORK, { recursive: true });
const W = fs.mkdtempSync(path.resolve(WORK) + '/filters-'), D = W + '/data', M = W + '/media'; fs.mkdirSync(D);
for (const f of ['Films/Plain (2001).mp4', 'Films/Disc (2002)/BDMV/STREAM/00000.m2ts', 'Home/With/Copy/BDMV/STREAM/00000.m2ts', 'Home/Without/clip.mp4', 'Home/None/text.txt']) { fs.mkdirSync(path.dirname(`${M}/${f}`), { recursive: true }); fs.writeFileSync(`${M}/${f}`, 'x'); }
let server, token = '';
const send = async (m, q, d, auth) => { const r = await fetch(U + q, { method: m, headers: { 'Content-Type': 'application/json', Authorization: auth ?? `MediaBrowser Client="t", Device="t", DeviceId="t", Version="1"${token ? `, Token="${token}"` : ''}` }, body: d && JSON.stringify(d) }), x = await r.text(); let j; try { j = JSON.parse(x); } catch { j = x; } return { s: r.status, j }; };
try {
    await new Promise(z => { const a = spawn(PROGRAM, ['--data', D, '--add-user', 'boss'], { stdio: ['pipe', 'ignore', 'ignore'] }); a.stdin.end('pw1234\n'); a.on('exit', z); });
    // Somebody else's server on the port would answer in place of ours
    if (await fetch(U + '/health').then(() => true, () => false)) throw new Error(`port ${port} is taken`);
    fs.writeFileSync(D + '/config.json', JSON.stringify({ port, address: '127.0.0.1', discovery: false, checkUpdates: false, libraries: [{ name: 'Films', kind: 'movies', paths: [M + '/Films'] }, { name: 'Home', kind: 'homevideos', paths: [M + '/Home'] }] }));
    server = spawn(PROGRAM, ['--data', D], { env: { ...process.env, MODULE_TOKEN: TOKEN, TMDB_API: 'http://127.0.0.1:9' }, stdio: 'ignore' });
    for (let i = 0; ; i++) { try { if ((await fetch(U + '/health')).ok) break; } catch { /* not yet */ } if (i > 100 || server.exitCode !== null) throw new Error('the server does not start'); await rest(100); }
    token = (await send('POST', '/Users/AuthenticateByName', { Username: 'boss', Pw: 'pw1234' })).j.AccessToken;
    for (let i = 0; i < 100; i++) { const s = (await send('GET', '/_module/status', null, 'Bearer ' + TOKEN)).j.scan; if (s.finishedAt && !s.running) break; await rest(100); }
    const view = Object.fromEntries((await send('GET', '/UserViews')).j.Items.map(v => [v.Name, v.Id]));
    // How many are left of: everything, the films' page, the home videos' page (its folders and video, not what is in them)
    const counts = async query => Promise.all(['recursive=true', `parentId=${view.Films}&recursive=true`, `parentId=${view.Home}`].map(async where => { const v = (await send('GET', `/Items?${where}${query && '&' + query}`)).j; return v.TotalRecordCount === v.Items?.length ? v.TotalRecordCount : v; }));
    const ALL = [7, 2, 3], NONE = [0, 0, 0];
    is('without a filter', await counts(''), ALL);
    for (const name of ['Is3D', 'HasTrailer', 'HasSpecialFeature', 'HasThemeSong', 'HasThemeVideo']) {
        is(`${name}=true`, await counts(`${name}=true`), NONE);
        is(`${name}=false`, await counts(`${name}=false`), ALL);
    }
    for (const [types, wanted] of [['Bluray', [3, 1, 1]], ['BluRay', [3, 1, 1]], ['Dvd', NONE], ['Iso', NONE], ['VideoFile', [3, 1, 1]], ['Dvd,Bluray', [3, 1, 1]], ['Bluray,VideoFile', [6, 2, 2]]])
        is(`VideoTypes=${types}`, await counts(`VideoTypes=${types}`), wanted);
    const items = (await send('GET', '/Items?recursive=true&includeItemTypes=Movie,Video&sortBy=SortName')).j.Items;
    // The answers call a disc's film a plain file too, until it is decided whether to say BluRay as Jellyfin does.
    is('what each video says it is', items.map(i => [i.Name, i.VideoType]), [['clip', 'VideoFile'], ['Copy', 'VideoFile'], ['Disc', 'VideoFile'], ['Plain', 'VideoFile']]);
} finally {
    if (server && server.exitCode === null) { const end = new Promise(z => server.on('exit', z)); server.kill(); await end; }
    fs.rmSync(W, { recursive: true, force: true });
}
console.log(bad ? `${bad} FAILED, ${good} ok` : `all ${good} passed`); process.exit(bad ? 1 : 0);
