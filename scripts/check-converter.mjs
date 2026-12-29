// Converting a film's sound with FFmpeg, against the finished server: the answer to a player, the list and the pieces,
// seeking, the space the pieces take, and that no FFmpeg is left behind. Needs ffmpeg; Linux; all on 127.0.0.1.
// usage: check-converter.mjs <server program> [<work folder>]      The work folder is wiped, and takes about 1 GB.
import { spawn, execFileSync } from 'node:child_process'; import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path';
const PROGRAM = path.resolve(process.argv[2]), W = path.resolve(process.argv[3] || path.join(os.homedir(), '.local/share/crabaret-check-converter'));
const PORT = 8133, U = `http://127.0.0.1:${PORT}`, D = W + '/data', FILM = W + '/films/Big (2000).mkv', PW = 'pw' + Math.random().toString(36).slice(2, 10);
const rest = ms => new Promise(z => setTimeout(z, ms));
let bad = 0; const is = (n, ok, more = '') => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : JSON.stringify(more)?.slice(0, 600)); };

// 100 seconds of noise at 48 Mbit/s, so that the pieces soon take more room than they may, with keyframes every 2 s
fs.rmSync(W, { recursive: true, force: true }); fs.mkdirSync(W + '/films', { recursive: true }); fs.mkdirSync(D);
execFileSync('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'testsrc2=s=1280x720:r=25:d=100', '-f', 'lavfi', '-i', 'sine=f=440:r=48000:d=100',
    '-vf', 'noise=alls=60:allf=t', '-c:v', 'mpeg4', '-g', '50', '-b:v', '48M', '-minrate', '48M', '-maxrate', '48M', '-bufsize', '12M', '-c:a', 'ac3', FILM]);
fs.writeFileSync(D + '/config.json', JSON.stringify({ port: PORT, discovery: false, checkUpdates: false, libraries: [{ name: 'Films', kind: 'movies', path: W + '/films' }] }));
const addUser = n => execFileSync(PROGRAM, ['--data', D, '--add-user', n], { input: PW + '\n', stdio: ['pipe', 'ignore', 'ignore'] });
addUser('boss'); addUser('second');

let server, said = '', code;
const start = async (more = []) => {
    said = ''; code = null; server = spawn(PROGRAM, ['--data', D, ...more], { stdio: ['ignore', 'pipe', 'pipe'] });
    server.stderr.on('data', d => said += d); server.stdout.resume(); server.on('exit', c => code = c);
    for (let i = 0; i < 300; i++) { await rest(100); if (said.includes('scan finished') && said.includes('the converter is')) return; }
    throw new Error('the server did not get ready: ' + said);
};
const stop = async (signal = 'SIGTERM') => { if (server.exitCode === null && server.signalCode === null) { server.kill(signal); await new Promise(z => server.once('exit', z)); } };
const ask = async (method, q, body, who, headers = {}) => {
    const r = await fetch(U + q, { method, headers: { 'Content-Type': 'application/json', Authorization: `MediaBrowser Client="check", Device="${who?.device || 'd'}", DeviceId="${who?.device || 'd'}", Version="1"${who?.token ? `, Token="${who.token}"` : ''}`, ...headers }, body: body && JSON.stringify(body) });
    const bytes = Buffer.from(await r.arrayBuffer()); let json; try { json = JSON.parse(bytes); } catch { }
    return { status: r.status, bytes, text: bytes.toString(), json };
};
const signIn = async (name, device) => ({ device, token: (await ask('POST', '/Users/AuthenticateByName', { Username: name, Pw: PW }, { device })).json.AccessToken });

/** The FFmpegs at work in our folder */
const ffmpegs = () => fs.readdirSync('/proc').filter(p => /^\d+$/.test(p)).filter(p => { try { const a = fs.readFileSync(`/proc/${p}/cmdline`, 'utf8').split('\0'); return /ffmpeg$/.test(a[0]) && a.some(x => x.startsWith('file:' + W)); } catch { return false; } }).map(Number);
const until = async (f, ms = 8000) => { for (let t = 0; t < ms; t += 100) { if (await f()) return true; await rest(100); } return false; };
const gone = () => until(() => ffmpegs().length === 0);
/** Bytes the pieces take now */
const onDisk = () => { let all = 0; try { for (const t of fs.readdirSync(D + '/watching')) for (const f of fs.readdirSync(`${D}/watching/${t}`)) { try { all += fs.statSync(`${D}/watching/${t}/${f}`).size; } catch { } } } catch { } return all; };
const piece = n => `v-${String(n).padStart(5, '0')}.m4s`;

// What a browser that can show this picture and play AAC sends
const profile = {
    DirectPlayProfiles: [{ Type: 'Video', Container: 'mp4', VideoCodec: 'mpeg4,h264', AudioCodec: 'aac' }],
    TranscodingProfiles: [{ Type: 'Video', Container: 'mp4', Protocol: 'hls', VideoCodec: 'mpeg4,h264', AudioCodec: 'aac' }]
};

try {
    await start(['--restarts']);
    is('the converter is ready', said.includes('the converter is ready'), said);
    let me = await signIn('boss', 'first');
    const film = (await ask('GET', '/Items?recursive=true&includeItemTypes=Movie', null, me)).json.Items[0].Id;
    const info = (who, more = {}) => ask('POST', `/Items/${film}/PlaybackInfo`, { DeviceProfile: profile, ...more }, who);
    const open = async (who, more) => {
        const j = (await info(who, more)).json, source = j.MediaSources[0], url = source.TranscodingUrl;
        return { j, source, url, base: url?.split('?')[0].replace('/main.m3u8', ''), ticket: j.PlaySessionId };
    };

    const before = fs.readFileSync(D + '/config.json', 'utf8');
    const set = await ask('POST', '/Crabaret/Settings', { ffmpegPath: '/bin/true' }, me);
    is('the program that converts cannot be chosen over the network', set.status >= 400 && fs.readFileSync(D + '/config.json', 'utf8') === before, set.text);

    let v = await open(me);
    is('the answer: converted, sound only', v.url && v.source.SoundOnly === true && v.source.SupportsDirectPlay === false && v.source.CanConvert === false && !v.j.ErrorCode, v.j);
    const small = await open(me, { EnableDirectPlay: false, EnableDirectStream: false, MaxStreamingBitrate: 1000000 });
    is('a smaller copy is not answered with a full one', !small.url && small.j.ErrorCode === 'NoCompatibleStream' && /only convert the sound/.test(small.j.ErrorText), small.j);

    v = await open(me);
    const list = await ask('GET', v.url);
    const lengths = [...list.text.matchAll(/#EXTINF:([\d.]+),/g)].map(m => Number(m[1])), count = lengths.length;
    is('the list: every piece of the film, at least 6 s each but the last', list.status === 200 && list.text.includes('#EXT-X-ENDLIST') && lengths.slice(0, -1).every(l => l >= 6) && Math.abs(lengths.reduce((a, b) => a + b, 0) - 100) < 0.5 && !list.text.includes('STREAM-INF'), list.text);
    is('one FFmpeg at work', await until(() => ffmpegs().length === 1), ffmpegs());
    const init = await ask('GET', `${v.base}/v-start.mp4`), first = await ask('GET', `${v.base}/${piece(0)}`);
    is('the start piece and the first piece', init.status === 200 && init.bytes.includes('moov') && init.bytes.includes('mp4a') && first.status === 200 && first.bytes.includes('moof'), [init.status, first.status]);
    for (let n = 1; n < 4; n++) is(`piece ${n}`, (await ask('GET', `${v.base}/${piece(n)}`)).status === 200);
    // Beyond the piece asked for last: about 200 MB, give or take a piece
    const ahead = () => fs.readdirSync(`${D}/watching/${v.ticket}`).filter(f => f.endsWith('.m4s') && f > piece(3)).reduce((a, f) => a + fs.statSync(`${D}/watching/${v.ticket}/${f}`).size, 0);
    await rest(2000); const held = ahead(); await rest(1500);
    is('it waits when far enough ahead', ahead() === held && held >= 200 << 20 && held < 260 << 20 && ffmpegs().length === 1, [held, ahead(), ffmpegs()]);

    let was = ffmpegs()[0];
    const far = await ask('GET', `${v.base}/${piece(count - 3)}`);
    is('a seek far ahead', far.status === 200 && far.bytes.includes('moof'), far.status);
    is('by a new FFmpeg, and the old one is gone', !ffmpegs().includes(was) && ffmpegs().length <= 1, [was, ffmpegs()]);
    is('a seek back', (await ask('GET', `${v.base}/${piece(1)}`)).status === 200);

    let most = 0, missed = [];
    for (let n = 0; n < count; n++) { const r = await ask('GET', `${v.base}/${piece(n)}`); if (r.status !== 200) missed.push([n, r.status]); most = Math.max(most, onDisk()); }
    is('the whole film, piece by piece', !missed.length, missed);
    // One piece may be in the making beside those kept
    is('the pieces never take more than they may', most < (400 << 20) + (60 << 20), most >> 20);
    is('at the end of the film FFmpeg is done', await gone(), ffmpegs());
    const trimmed = !fs.existsSync(`${D}/watching/${v.ticket}/${piece(0)}`);
    is('the first piece has made room for later ones', trimmed, fs.readdirSync(`${D}/watching/${v.ticket}`));
    const again = await ask('GET', `${v.base}/${piece(0)}`);
    is('and is made again when it is asked for', again.status === 200 && again.bytes.length === first.bytes.length, [again.status, again.bytes.length, first.bytes.length]);

    // Three can watch at once. The fourth is told that it is busy.
    const watches = async (who) => { const o = await open(who); if (!o.url) return o; await ask('GET', o.url); o.got = (await ask('GET', `${o.base}/${piece(0)}`)).status; return o; };
    const two = await signIn('second', 'two'), three = await signIn('second', 'three'), four = await signIn('boss', 'four');
    const b = await watches(two), c = await watches(three);
    is('a second and a third viewer watch too', b.got === 200 && c.got === 200, [b.got ?? b.j, c.got ?? c.j]);
    is('each with an FFmpeg of its own', await until(() => ffmpegs().length === 3), ffmpegs());
    const no = await open(four);
    is('a fourth viewer is told that it is busy', !no.url && no.j.ErrorCode === 'RateLimitExceeded', no.j);
    is('and the three go on', (await ask('GET', `${v.base}/${piece(1)}`)).status === 200 && (await ask('GET', `${b.base}/${piece(1)}`)).status === 200 && (await ask('GET', `${c.base}/${piece(1)}`)).status === 200);
    const b2 = await watches(two);
    is('a viewer who opens a film again keeps to their own place', b2.got === 200 && (await ask('GET', `${b.base}/v-start.mp4`)).status === 404 && (await ask('GET', `${v.base}/v-start.mp4`)).status === 200 && (await ask('GET', `${c.base}/v-start.mp4`)).status === 200, b2.got ?? b2.j);
    await ask('DELETE', `/Videos/ActiveEncodings?playSessionId=${b2.ticket}`, null, two);
    is('one stops: two go on', await until(() => ffmpegs().length === 2) && (await ask('GET', `${v.base}/${piece(2)}`)).status === 200 && (await ask('GET', `${c.base}/${piece(2)}`)).status === 200, ffmpegs());
    const d = await watches(four);
    is('and the fourth has a place now', d.got === 200, d.got ?? d.j);
    for (const [o, who] of [[c, three], [d, four]]) await ask('DELETE', `/Videos/ActiveEncodings?playSessionId=${o.ticket}`, null, who);
    is('the others stop: one FFmpeg again at most', await until(() => ffmpegs().length <= 1), ffmpegs());

    await ask('DELETE', `/Videos/ActiveEncodings?playSessionId=${v.ticket}`, null, me);
    is('stopped: no FFmpeg', await gone(), ffmpegs());
    is('and no pieces', await until(() => onDisk() === 0), onDisk());

    // Opened in the middle of the film, as when somebody goes on where they were
    v = await open(me, { StartTimeTicks: 600000000 });
    const later = await ask('GET', v.url), starts = [...later.text.matchAll(/#EXTINF:([\d.]+),/g)].reduce((a, m) => [...a, a.at(-1) + Number(m[1])], [0]);
    const middle = starts.findIndex(s => s > 60) - 1;
    const begin = await ask('GET', `${v.base}/v-start.mp4`), there = await ask('GET', `${v.base}/${piece(middle)}`);
    is('opened at 60 s: the start piece and the piece of that moment', middle > 0 && begin.status === 200 && there.status === 200 && there.bytes.includes('moof'), [middle, begin.status, there.status]);
    is('made by a run that began there, not at the start', ffmpegs().length <= 1 && !fs.existsSync(`${D}/watching/${v.ticket}/${piece(0)}`), ffmpegs());
    await ask('DELETE', `/Videos/ActiveEncodings?playSessionId=${v.ticket}`, null, me); await gone();

    // An FFmpeg that dies: the player is told, and it is not started again and again
    v = await open(me); await ask('GET', v.url); await ask('GET', `${v.base}/${piece(0)}`); await rest(1500);
    was = ffmpegs()[0]; process.kill(was, 'SIGKILL');
    let status = 200, n = 1; while (status === 200 && n < count) status = (await ask('GET', `${v.base}/${piece(n++)}`)).status;
    const seen = new Set(); for (let i = 0; i < 20; i++) { await ask('GET', `${v.base}/${piece(count - 1)}`); ffmpegs().forEach(p => seen.add(p)); await rest(100); }
    is('a killed FFmpeg: the player gets an error', status === 500, [status, n]);
    is('and no new one is started', seen.size === 0 && said.includes('cannot convert the sound'), [...seen]);

    // Signing out
    v = await open(me); await ask('GET', v.url); await ask('GET', `${v.base}/${piece(0)}`);
    is('at work again', ffmpegs().length === 1, ffmpegs());
    await ask('POST', '/Sessions/Logout', {}, me);
    is('signed out: no FFmpeg', await gone(), ffmpegs());

    // The server starts again, is stopped, or dies, while somebody watches
    const watching = async () => { me = await signIn('boss', 'first'); v = await open(me); await ask('GET', v.url); await ask('GET', `${v.base}/${piece(0)}`); return ffmpegs().length === 1; };
    is('watching', await watching());
    await ask('POST', '/System/Restart', {}, me);
    is('a restart leaves no FFmpeg', await until(() => code !== null) && code === 10 && await gone(), [code, ffmpegs()]);
    await start(); is('watching after it', await watching());
    { const more = await watches(await signIn('second', 'two')); is('and somebody beside them', more.got === 200 && await until(() => ffmpegs().length === 2), [more.got, ffmpegs()]); }
    await stop();
    is('a stop leaves no FFmpeg', await gone(), ffmpegs());
    await start(); is('watching once more', await watching());
    await rest(1500); await stop('SIGKILL');
    is('a server that is killed leaves no FFmpeg either', await gone(), ffmpegs());
} catch (e) { is('finished', false, e.stack); }
await stop('SIGKILL');
for (const p of ffmpegs()) process.kill(p, 'SIGKILL');
fs.writeFileSync(W + '/server.log', said); fs.rmSync(W + '/films', { recursive: true, force: true }); fs.rmSync(D + '/watching', { recursive: true, force: true });
console.log(bad ? bad + ' FAILED' : 'all passed'); process.exit(bad ? 1 : 0);
