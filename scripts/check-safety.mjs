// What protects the server, seen from outside: links, places on the disk, limits, waits after wrong passwords, the end of a sign-in, pages in frames,
// films during which the server stopped. Each part fails when its protection is taken out.
// usage: check-safety.mjs <server program>     needs ffmpeg; Linux. Everything stays on 127.0.0.1.
import { spawn, spawnSync } from 'node:child_process'; import fs from 'node:fs'; import http from 'node:http'; import net from 'node:net'; import os from 'node:os';
process.env.UPDATE_FILE ??= 'http://127.0.0.1:9/'; // tests ask GitHub nothing
const [, , PROGRAM] = process.argv, port = 8085, rest = ms => new Promise(z => setTimeout(z, ms));
let bad = 0; const is = (n, a, b) => { const ok = JSON.stringify(a) === JSON.stringify(b); if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : `got ${JSON.stringify(a)?.slice(0, 400)} wanted ${JSON.stringify(b)}`); };
const W = fs.mkdtempSync(os.tmpdir() + '/safety-'), M = W + '/Movies', OUT = W + '/elsewhere', D = W + '/data', WEB = W + '/web', SECRET = 'nobody-may-read-this';
for (const x of [M, OUT, D, WEB]) fs.mkdirSync(x);
const film = (name, make) => { const d = `${M}/${name}`; fs.mkdirSync(d); make(`${d}/${name}`, d); };
const r0 = spawnSync('ffmpeg', ['-v', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc2=s=320x180:r=10:d=8', '-f', 'lavfi', '-i', 'sine=d=8', '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-movflags', '+faststart', W + '/v.mp4']); if (r0.status) throw new Error(String(r0.stderr));
fs.writeFileSync(OUT + '/secret.txt', SECRET); fs.copyFileSync(W + '/v.mp4', OUT + '/other.mp4'); fs.writeFileSync(WEB + '/index.html', '<p>hello');
film('Good (2001)', (f, d) => { fs.copyFileSync(W + '/v.mp4', f + '.mp4'); fs.writeFileSync(f + '.en.srt', '1\n00:00:01,000 --> 00:00:03,000\nHello\n'); fs.writeFileSync(d + '/poster.jpg', Buffer.concat([Buffer.from([255, 216, 255]), Buffer.alloc(200_000, 1)])); });
film('Linked (2002)', f => fs.symlinkSync(OUT + '/other.mp4', f + '.mp4'));
film('Bad link (2003)', (f, d) => { fs.symlinkSync(OUT + '/secret.txt', f + '.mp4'); fs.symlinkSync(OUT + '/secret.txt', d + '/poster.jpg'); });
film('Bad words (2004)', f => { fs.copyFileSync(W + '/v.mp4', f + '.mp4'); fs.symlinkSync(OUT + '/secret.txt', f + '.en.srt'); });
film('Swapped (2005)', f => fs.copyFileSync(W + '/v.mp4', f + '.mp4'));
// The end of a film may be anything: long enough to be still on its way when the sign-in ends
film('Long (2006)', f => { fs.copyFileSync(W + '/v.mp4', f + '.mp4'); fs.truncateSync(f + '.mp4', 200 << 20); });
// A list of so many pieces that there is time to stop the server in the middle of it
film('Pieces (2007)', (f, d) => { fs.writeFileSync(d + '/p0.ts', 'x'); fs.writeFileSync(d + '/master.m3u8', '#EXTM3U\n#EXT-X-TARGETDURATION:4\n' + Array.from({ length: 150_000 }, (_, i) => `#EXTINF:4,\np${i}.ts\n`).join('') + '#EXT-X-ENDLIST\n'); });
// Subtitles inside the film
fs.writeFileSync(W + '/s.srt', '1\n00:00:01,000 --> 00:00:03,000\nHello\n'); const r1 = spawnSync('ffmpeg', ['-v', 'error', '-y', '-i', W + '/v.mp4', '-i', W + '/s.srt', '-c', 'copy', '-c:s', 'srt', W + '/v.mkv']); if (r1.status) throw new Error(String(r1.stderr));
for (const n of ['Kept (2008)', 'Stuck (2009)', 'Stuck too (2010)']) film(n, f => fs.copyFileSync(W + '/v.mkv', f + '.mkv'));
fs.writeFileSync(D + '/config.json', JSON.stringify({ port, discovery: false, checkUpdates: false, address: '127.0.0.1', trustedProxies: ['127.0.0.1'], libraries: [{ name: 'films', kind: 'movies', path: M }] }));
for (const u of ['boss', 'ana']) spawnSync(PROGRAM, ['--data', D, '--add-user', u], { input: 'pw1234\n' });
let server, said = ''; const scans = () => said.split('scan finished').length - 1;
const until = async (f, s = 20) => { for (const end = Date.now() + s * 1000; Date.now() < end;) { const v = await f(); if (v) return v; await rest(5); } return false; };
const start = async (wait = true) => { said = ''; server = spawn(PROGRAM, ['--data', D, '--web', WEB], { stdio: ['ignore', 'ignore', 'pipe'] }); server.stderr.on('data', t => { said += t; }); if (wait) await until(() => scans() > 0); };
const stop = async (how = 'SIGTERM') => { const end = new Promise(z => server.on('exit', z)); server.kill(how); await end; };
/** One request on a connection of its own. `from`: the address it comes from, as told by a proxy on this device. */
const ask = (method, path, { token, body, from = '10.0.0.1', device = 'd', headers = {} } = {}) => new Promise(z => {
    const t = body && JSON.stringify(body), r = http.request({ host: '127.0.0.1', port, method, path, agent: false, headers: { 'X-Forwarded-For': from, Authorization: `MediaBrowser Client="c", Device="d", DeviceId="${device}", Version="1"${token ? `, Token="${token}"` : ''}`, ...t && { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(t) }, ...headers } }, a => {
        const all = []; a.on('data', b => all.push(b)); a.on('error', () => z({ code: 'cut' })); a.on('end', () => { const s = Buffer.concat(all).toString('latin1'); let j; try { j = JSON.parse(s); } catch { /* not JSON */ } z({ code: a.statusCode, text: s, j, h: a.headers }); }); });
    r.on('error', e => z({ code: e.code })); r.end(t); });
const signIn = (name, pw, o) => ask('POST', '/Users/AuthenticateByName', { body: { Username: name, Pw: pw }, ...o });
const codes = async (n, f) => { const v = []; for (let i = 0; i < n; i++) v.push((await f(i)).code); return v.join(' '); };
/** A connection of its own, to send what no proper program would. What came back, and after how many milliseconds it was closed. */
const wire = (text, wait = 5000) => new Promise(z => { const t = Date.now(), c = net.connect(port, '127.0.0.1', () => { if (text) c.write(text); }); let got = ''; const end = closed => { c.destroy(); z({ got, closed, ms: Date.now() - t }); }; c.on('data', b => { got += b.toString('latin1'); }); c.on('error', () => 0); c.on('close', () => end(true)); setTimeout(() => end(false), wait); });

try {
    await start(); let boss = (await signIn('boss', 'pw1234', { device: 'b' })).j.AccessToken, ana = (await signIn('ana', 'pw1234', { device: 'a' })).j.AccessToken;
    const all = (await ask('GET', '/Items?recursive=true&includeItemTypes=Movie', { token: boss })).j.Items, id = n => all.find(i => i.Name === n).Id, play = (n, o) => ask('GET', `/Videos/${id(n)}/stream?static=true`, { token: ana, ...o });
    is('all films are listed', all.length, 10);

    // ---- subtitles that were taken out before do not wait for those that are being taken out. Two films become pipes that never say anything, so that work does not end.
    const lines = n => ask('GET', `/Videos/${id(n)}/${id(n)}/Subtitles/2/0/Stream.vtt`, { token: ana }), kept = async () => { const a = await Promise.race([lines('Kept'), rest(3000)]); return [a?.code, a?.text.includes('Hello')]; };
    is('subtitles from inside a film', await kept(), [200, true]);
    const stuck = ['Stuck', 'Stuck too'].map((n, i) => ({ n, f: `${M}/${n} (20${i ? '10' : '09'})/${n} (20${i ? '10' : '09'}).mkv`, pipe: `${W}/pipe${i}`, over: false }));
    for (const x of stuck) { spawnSync('mkfifo', [x.pipe + 'n']); fs.renameSync(x.pipe + 'n', x.f); x.asked = lines(x.n).then(() => { x.over = true; }); }
    await rest(1000); is('two others are still being taken out, and the kept ones are there at once', [stuck.map(x => x.over), await kept()], [[false, false], [200, true]]);
    for (const x of stuck) { fs.renameSync(x.f, x.pipe); fs.copyFileSync(W + '/v.mkv', x.f); }
    // Whoever still waits for the pipe is let go
    for (let i = 0; i < 50 && !stuck.every(x => x.over); i++) { for (const x of stuck) { try { fs.closeSync(fs.openSync(x.pipe, fs.constants.O_WRONLY | fs.constants.O_NONBLOCK)); } catch { /* nobody waits for it */ } } await rest(100); }
    is('and the others go on', stuck.map(x => x.over), [true, true]);

    // ---- links
    is('a film, and a link from a film to a film', [(await play('Good')).code, (await play('Linked')).code], [200, 200]);
    const film3 = await play('Bad link'), words = await ask('GET', `/Videos/${id('Bad words')}/${id('Bad words')}/Subtitles/2/0/Stream.vtt`, { token: ana }), picture = await ask('GET', `/Items/${id('Bad link')}/Images/Primary`, { token: ana });
    is('a link to something else is not sent: film, subtitles, picture', [film3, words, picture].map(r => [r.code, r.text.includes(SECRET)]), [[404, false], [404, false], [404, false]]);
    const at = `${M}/Swapped (2005)/Swapped (2005).mp4`, swap = spawn(process.execPath, ['-e', `const fs=require('fs'),[at,good,bad]=process.argv.slice(1);for(;;){try{fs.symlinkSync(bad,at+'l')}catch{}fs.renameSync(at+'l',at);try{fs.linkSync(good,at+'g')}catch{}fs.renameSync(at+'g',at)}`, at, W + '/v.mp4', OUT + '/secret.txt'], { stdio: 'ignore' });
    let seen = 0, fine = 0; const swapped = async () => { for (let i = 0; i < 700; i++) { const r = await play('Swapped', { headers: { Range: 'bytes=0-30' } }); seen += r.text?.includes(SECRET); fine += r.code === 206; } }; await Promise.all([1, 2, 3, 4].map(swapped)); swap.kill();
    is('nor when the link is put there at the very moment', [seen, fine > 0], [0, true]);

    // ---- where things are on this computer
    const places = async token => { const o = []; for (const [m, p, body] of [['GET', '/Items?recursive=true&fields=Path,MediaSources,MediaStreams'], ['GET', `/Items/${id('Good')}`], ['POST', `/Items/${id('Good')}/PlaybackInfo`, { DeviceProfile: {} }], ['GET', '/Library/VirtualFolders'], ['GET', '/Sessions']]) o.push((await ask(m, p, { token, body })).text.includes(M)); return o; };
    await ask('POST', '/Sessions/Playing', { token: ana, body: { ItemId: id('Good'), MediaSourceId: id('Good'), PositionTicks: 0 } });
    is('people do not learn where the films lie', await places(ana), [false, false, false, false, false]); is('an administrator does', (await places(boss)).slice(0, 3), [true, true, true]);

    // ---- what one connection may do
    const post = n => { const b = JSON.stringify({ CustomPrefs: { x: 'y'.repeat(n) } }); return `POST /DisplayPreferences/a?client=c&api_key=${ana} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: ${b.length}\r\n\r\n${b}`; }, count = r => r.got.split('HTTP/1.1 204').length - 1, long = 'A: ' + 'b'.repeat(1000) + '\r\n';
    is('many long bodies on one connection, each after the last answer', await new Promise(z => { let n = 0; const c = net.connect(port, '127.0.0.1', () => c.write(post(100_000))), end = () => { c.destroy(); z(n); }; c.on('data', () => { if (++n < 30) c.write(post(100_000)); else end(); }); c.on('error', () => 0); c.on('close', end); setTimeout(end, 8000); }), 30);
    is('and without waiting for the answers', count(await wire(post(100_000).repeat(12), 2500)), 12);
    is('a body in parts of its own, then another request', count(await wire(`POST /DisplayPreferences/a?client=c&api_key=${ana} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n18a88\r\n${JSON.stringify({ CustomPrefs: { x: 'y'.repeat(101_000 - 24) } }).padEnd(0x18a88)}\r\n0\r\n\r\n` + post(10), 2500)), 2);
    const big = async before => { const r = await wire(before + 'GET /health HTTP/1.1\r\nHost: x\r\n' + long.repeat(80) + '\r\n', 3000); return [r.closed, r.got.split('Healthy').length - 1]; };
    is('headers of 80 KB are refused, also in a later request', [await big(''), await big('GET /health HTTP/1.1\r\nHost: x\r\n\r\n'), await big('\r\n\r\n')], [[true, 0], [true, 1], [true, 0]]);
    is('a stranger cannot send much', (await signIn('x'.repeat(70_000), 'x')).code, 413);
    const silent = await Promise.all(['', 'GET /health HTTP/1.1\r\n'].map(t => wire(t, 26_000))); is('who says nothing, or stops in the middle, is sent away after 20 seconds', silent.map(r => r.closed && r.ms > 15_000 && r.ms < 25_000), [true, true]);
    const pictures = await Promise.all(Array.from({ length: 150 }, () => ask('GET', `/Items/${id('Good')}/Images/Primary`, { token: ana }))); is('150 pictures at the same moment', pictures.filter(r => r.code === 200).length, 150);

    // ---- wrong passwords
    is('five mistakes, then a wait', await codes(7, () => signIn('ana', 'no', { from: '10.0.0.5', device: 'x' })), '401 401 401 401 401 429 429');
    const held = await signIn('ana', 'pw1234', { from: '10.0.0.5', device: 'x' }); is('which says how long, also to the right password', [held.code, held.h['retry-after'] > 0], [429, true]);
    is('others and known devices notice nothing', [(await signIn('ana', 'pw1234', { from: '10.0.0.6', device: 'y' })).code, (await signIn('ana', 'pw1234', { from: '10.0.0.5', device: 'a' })).code], [200, 200]);
    ana = (await signIn('ana', 'pw1234', { device: 'a' })).j.AccessToken;
    const kb = () => +/VmHWM:\s+(\d+)/.exec(fs.readFileSync(`/proc/${server.pid}/status`))[1]; await stop(); await start(); const low = kb();
    for (let i = 0; i < 24; i++) { const b = JSON.stringify({ Username: 'n' + i, Pw: 'x' }), c = net.connect(port, '127.0.0.1'); c.on('error', () => 0); c.write(`POST /Users/AuthenticateByName HTTP/1.1\r\nHost: x\r\nX-Forwarded-For: 10.0.1.${i}\r\nAuthorization: MediaBrowser Client="c", Device="d", DeviceId="z", Version="1"\r\nContent-Type: application/json\r\nContent-Length: ${b.length}\r\n\r\n${b}`); await rest(4); c.destroy(); }
    await rest(1500); is('who hangs up does not make room for more work (memory for two passwords at a time)', kb() - low < 60 << 10, true);

    // ---- a film goes on after a restart, and ends with the sign-in
    const info = (await ask('POST', `/Items/${id('Good')}/PlaybackInfo`, { token: ana, body: { DeviceProfile: { SubtitleProfiles: [{ Format: 'vtt', Method: 'External' }] } } })).j, sub = info.MediaSources[0].MediaStreams.find(s => s.DeliveryUrl).DeliveryUrl, own = `/Videos/${id('Good')}/stream?static=true&PlaySessionId=${info.PlaySessionId}`, get = async () => [(await ask('GET', sub)).code, (await ask('GET', own)).code];
    is('the addresses for a player need no sign-in', await get(), [200, 200]); await stop(); await start(); const other = own.replace(id('Good'), id('Long'));
    is('after a restart they open no other film', (await ask('GET', other)).code, 401); is('and hold for their own', await get(), [200, 200]);
    is('also then for that film only, and not with other letters', [(await ask('GET', other)).code, (await ask('GET', own.slice(0, -1) + (own.endsWith('0') ? '1' : '0'))).code], [401, 401]);
    const sent = new Promise(z => { const r = http.get({ host: '127.0.0.1', port, agent: false, path: `/Videos/${id('Long')}/stream?static=true&api_key=${ana}` }, a => { let n = 0, waits = false; a.on('data', b => { n += b.length; if (n > 4 << 20 && !waits) { waits = true; a.pause(); setTimeout(() => a.resume(), 1500); } }); a.on('error', () => z(n < 200 << 20)); a.on('end', () => z(false)); }); r.on('error', () => z(true)); });
    const socket = new WebSocket(`ws://127.0.0.1:${port}/socket?api_key=${ana}`), closed = new Promise(z => { socket.onclose = () => z(true); setTimeout(() => z(false), 8000); }); await new Promise(z => { socket.onopen = z; }); await rest(300);
    is('signed out', (await ask('POST', '/Sessions/Logout', { token: ana })).code, 204); is('the film on its way stops', await sent, true); is('the live connection closes', await closed, true); is('the addresses for a player end', await get(), [401, 401]);
    await stop(); await start(); is('also after another restart', await get(), [401, 401]);

    // ---- requests that wait for their turn, each with a long body
    ana = (await signIn('ana', 'pw1234', { device: 'pile' })).j.AccessToken;
    const memory = () => fs.readFileSync(`/proc/${server.pid}/status`, 'utf8').match(/VmRSS:\s+(\d+)/)[1] >> 10, bulk = `[${'0,'.repeat(950_000)}0]`;
    const line = (first, then = '') => new Promise(z => { const s = net.connect(port, '127.0.0.1', () => s.write(`${first} HTTP/1.1\r\nHost: x\r\nX-Forwarded-For: 10.0.0.7\r\n${then ? `Content-Type: application/json\r\nContent-Length: ${then.length}\r\n` : ''}\r\n${then}`)); s.on('error', () => 0); if (then) z(s); else s.once('data', () => { s.pause(); z(s); }); });
    const busy = await Promise.all(Array.from({ length: 64 }, () => line(`GET /Videos/${id('Long')}/stream?static=true&api_key=${ana}`))), before = memory();
    const waiting = await Promise.all(Array.from({ length: 12 }, () => line(`POST /Sessions/Playing?api_key=${ana}`, bulk))); let most = 0; for (let i = 0; i < 30; i++) { most = Math.max(most, memory()); await rest(100); }
    is('those who wait hold no memory', most - before < 60 || `${most - before} MB`, true); for (const s of [...busy, ...waiting]) s.destroy();

    // ---- pages
    const page = (await ask('GET', '/web/')).h, may = Object.fromEntries((page['content-security-policy'] ?? '').split(';').map(s => s.trim()).map(s => [s.split(' ')[0], s.split(' ').slice(1)]));
    is('no other website shows our pages inside its own', [page['x-frame-options'], may['frame-ancestors']], ['SAMEORIGIN', ["'self'"]]);
    is('style sheets may come from elsewhere, scripts may not', [may['style-src']?.includes('https:'), may['script-src']?.filter(s => ['*', 'https:', 'http:', 'data:', "'unsafe-inline'", "'unsafe-eval'"].includes(s))], [true, []]);

    // ---- a film during which the server stops
    let begun = 0; const note = () => fs.readFileSync(D + '/reading', 'utf8').split('\n')[0]; // what is being read just now
    const cut = async how => { const reading = await until(() => { try { return fs.statSync(D + '/reading').mtimeMs > begun && note().includes('master.m3u8'); } catch { return false; } }, 5); if (how === 'SIGKILL') server.kill('SIGSTOP'); await stop(how); return reading; };
    const look = async () => { await until(() => scans() > 0); await rest(700); boss = (await signIn('boss', 'pw1234', { device: 'b' })).j.AccessToken; const i = (await ask('GET', '/Items?recursive=true&includeItemTypes=Movie&fields=MediaStreams', { token: boss })).j.Items, p = i.find(x => x.Name === 'Pieces'); return [i.length, p?.MediaStreams?.length ?? null]; };
    await stop(); fs.writeFileSync(`${M}/Pieces (2007)/master.m3u8`, fs.readFileSync(`${M}/Pieces (2007)/master.m3u8`, 'utf8') + '\n');
    const poll = async how => { let n = 0; for (let i = 0; i < 3; i++) { begun = Date.now(); await start(false); n += await cut(how); } return n; };
    is('stopped in good order three times while reading it', await poll('SIGTERM') > 0, true); await start(); is('nothing is held against the film', await look(), [10, 2]); await stop();
    let died = 0; for (let i = 0; i < 8 && died < 2; i++) { begun = Date.now(); await start(false); died += await cut('SIGKILL') && note().includes('master.m3u8'); }
    is('the server died twice while reading it', died, 2); await start(); const n = await look(); is('the film is still listed, and no longer read', [n[0], /left alone/.test(said)], [10, true]);
    const told = async () => { const a = (await ask('GET', '/System/ActivityLog/Entries', { token: boss })).j.Items.filter(x => /left alone/.test(x.Name)).length, s = (await ask('GET', '/Crabaret/Settings', { token: boss })).j.scan.problems.filter(p => p.includes('master.m3u8')).length; return [a, s]; };
    is('the owner sees which and why', await told(), [1, 1]); is('and the film does not start', (await ask('GET', `/Videos/${id('Pieces')}/stream`, { token: boss })).code, 404);
    const was = scans(); await ask('POST', '/Library/Refresh', { token: boss }); await until(() => scans() > was + 1, 8); await rest(300); is('a scan by hand tries again', [await look(), (await told())[1]], [[10, 2], 0]);
} catch (e) { is('finished', e.stack, ''); }
await stop().catch(() => 0); fs.rmSync(W, { recursive: true, force: true }); console.log(bad ? `${bad} FAILED` : 'all passed'); process.exit(bad ? 1 : 0);
