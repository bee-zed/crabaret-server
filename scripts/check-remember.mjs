// The sound and subtitles somebody chose come back, over HTTP: per person, only real choices, switched off, after a changed file, and when a player cannot have them.
// usage: check-remember.mjs <server program>     needs ffmpeg
import { spawn, spawnSync } from 'node:child_process'; import fs from 'node:fs'; import os from 'node:os';
process.env.UPDATE_FILE ??= 'http://127.0.0.1:9/'; // tests ask GitHub nothing
const [, , PROGRAM] = process.argv, port = 8086, U = `http://127.0.0.1:${port}`, rest = ms => new Promise(z => setTimeout(z, ms));
let bad = 0; const is = (n, a, b) => { const ok = JSON.stringify(a) === JSON.stringify(b); if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : `got ${JSON.stringify(a)} wanted ${JSON.stringify(b)}`); };
const W = fs.mkdtempSync(os.tmpdir() + '/remember-'), M = W + '/Movies', D = W + '/data'; fs.mkdirSync(D); fs.mkdirSync(M);
const ff = (...a) => { const r = spawnSync('ffmpeg', ['-v', 'error', '-y', ...a]); if (r.status) throw new Error(String(r.stderr)); };
ff('-f', 'lavfi', '-i', 'testsrc2=s=320x180:r=10:d=8', '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', W + '/v.mp4');
ff('-f', 'lavfi', '-i', 'sine=d=8', '-c:a', 'aac', '-ac', '2', W + '/a.m4a'); fs.writeFileSync(W + '/s.srt', '1\n00:00:01,000 --> 00:00:03,000\nHello\n');
/** Sounds and subtitles by language; a star: the file's own first choice; an f: forced */
function film(name, sounds, words) {
    const all = [...sounds.map(l => ['a', l]), ...words.map(l => ['s', l])], n = { a: 0, s: 0 };
    ff('-i', W + '/v.mp4', ...all.flatMap(([k]) => ['-i', W + (k === 'a' ? '/a.m4a' : '/s.srt')]), '-map', '0', ...all.flatMap((_, i) => ['-map', String(i + 1)]), '-c', 'copy',
        ...all.flatMap(([k, l]) => { const i = n[k]++; return [`-metadata:s:${k}:${i}`, 'language=' + l.slice(0, 3), `-disposition:${k}:${i}`, l[3] === '*' ? 'default' : l[3] === 'f' ? 'forced' : '0']; }), `${M}/${name}.mkv`);
}
film('Many (2001)', ['eng*', 'swa', 'fra'], ['eng', 'swaf', 'swa']); film('Other (2002)', ['eng*', 'swa'], ['eng']);
// A film in pieces with two sounds
fs.mkdirSync(M + '/Pieces (2003)'); spawnSync('ffmpeg', ['-v', 'error', '-i', W + '/v.mp4', '-i', W + '/a.m4a', '-i', W + '/a.m4a', '-map', '0', '-map', '1', '-map', '2', '-c', 'copy', '-f', 'hls', '-hls_time', '2', '-hls_playlist_type', 'vod', '-master_pl_name', 'master.m3u8', '-var_stream_map', 'v:0,agroup:s a:0,agroup:s,language:eng,default:yes a:1,agroup:s,language:swa', M + '/Pieces (2003)/p%v.m3u8']);
fs.writeFileSync(D + '/config.json', JSON.stringify({ port, discovery: false, libraries: [{ name: 'M', kind: 'movies', path: M }] }));
for (const u of ['ana', 'bo']) await new Promise(z => { const a = spawn(PROGRAM, ['--data', D, '--add-user', u], { stdio: ['pipe', 'ignore', 'ignore'] }); a.stdin.end('pw1234\n'); a.on('exit', z); });
let s; const start = async () => { s = spawn(PROGRAM, ['--data', D], { env: { ...process.env, TMDB_API: 'http://127.0.0.1:9' }, stdio: 'ignore' }); for (let i = 0; i < 50; i++) { try { if ((await fetch(U + '/health')).ok) break; } catch { /* not yet */ } await rest(100); } };
const stop = async () => { const end = new Promise(z => s.on('exit', z)); s.kill(); await end; };
try {
    await start();
    const send = async (T, m, p, d) => { const r = await fetch(U + p, { method: m, headers: { 'Content-Type': 'application/json', Authorization: `MediaBrowser Client="t", Device="${T || 'x'}", DeviceId="${T || 'x'}", Version="1"` + (T ? `, Token="${T}"` : '') }, body: d && JSON.stringify(d) }), x = await r.text(); try { return JSON.parse(x); } catch { return x; } };
    const login = async u => (await (await fetch(U + '/Users/AuthenticateByName', { method: 'POST', headers: { 'Content-Type': 'application/json', Authorization: `MediaBrowser Client="t", Device="${u}", DeviceId="${u}", Version="1"` }, body: JSON.stringify({ Username: u, Pw: 'pw1234' }) })).json()).AccessToken;
    const [ana, bo] = [await login('ana'), await login('bo')];
    let ids = {}; const look = async () => { for (let i = 0; i < 50 && !(ids.Many && ids.Other && ids.Pieces); i++) { ids = Object.fromEntries((await send(ana, 'GET', '/Items?recursive=true&includeItemTypes=Movie')).Items.map(f => [f.Name, f.Id])); await rest(100); } }; await look();
    const phone = { DirectPlayProfiles: [{ Type: 'Video', Container: 'mkv' }], TranscodingProfiles: [{ Type: 'Video', Protocol: 'hls', VideoCodec: 'h264' }], SubtitleProfiles: [{ Format: 'vtt', Method: 'External' }] };
    const browser = { ...phone, CodecProfiles: [{ Type: 'VideoAudio', Conditions: [{ Condition: 'Equals', Property: 'IsSecondaryAudio', Value: 'false' }] }] };
    const source = async (T, f, more = {}, DeviceProfile = phone) => { const o = await send(T, 'POST', `/Items/${ids[f]}/PlaybackInfo`, { DeviceProfile, ...more }); return { ...o.MediaSources[0], why: o.ErrorCode, said: o.ErrorText }; };
    const both = s => [s.DefaultAudioStreamIndex, s.DefaultSubtitleStreamIndex], page = async (T, f) => (await send(T, 'GET', '/Items/' + ids[f])).MediaSources[0];
    const says = (T, step, f, body) => send(T, 'POST', '/Sessions/Playing' + step, { ItemId: ids[f], PositionTicks: 0, ...body }), sets = (T, c) => send(T, 'POST', '/Users/Configuration', c);
    const chosen = (a, w, Carried) => ({ TrackChoices: { ...(a != null && { Audio: { Index: a, Carried } }), ...(w != null && { Subtitle: { Index: w, Carried } }) } });

    is('nothing is remembered at first', [both(await page(ana, 'Many')), (await page(ana, 'Many')).TrackChoices], [[1, -1], {}]);
    await says(ana, '', 'Many', { AudioStreamIndex: 3, SubtitleStreamIndex: 4, ...chosen() }); await says(ana, '/Progress', 'Many', { AudioStreamIndex: 2, SubtitleStreamIndex: 4, ...chosen() });
    is('what an app of ours picks by itself is no choice', both(await page(ana, 'Many')), [1, -1]);
    await says(ana, '/Progress', 'Many', { AudioStreamIndex: 2, SubtitleStreamIndex: 6, ...chosen(2, 6) }); await says(ana, '/Stopped', 'Many', {});
    is('chosen: on the page of the film', both(await page(ana, 'Many')), [2, 6]); is('chosen: when it plays', both(await source(ana, 'Many')), [2, 6]); is('and marked as chosen', (await page(ana, 'Many')).TrackChoices, { Audio: { Carried: false, Index: 2 }, Subtitle: { Carried: false, Index: 6 } });
    is('other films do not change', both(await page(ana, 'Other')), [1, -1]); is('nor other people', [both(await page(bo, 'Many')), both(await source(bo, 'Many')), (await page(bo, 'Many')).TrackChoices], [[1, -1], [1, -1], {}]);
    is('what is asked for counts more', both(await source(ana, 'Many', { AudioStreamIndex: 3, SubtitleStreamIndex: -1 })), [3, -1]);
    await says(ana, '/Progress', 'Many', chosen(null, -1)); is('subtitles off', [both(await page(ana, 'Many')), both(await source(ana, 'Many'))], [[2, -1], [2, -1]]);
    await sets(ana, { AudioLanguagePreference: 'fra' }); is('a new preferred language changes no choice', both(await page(ana, 'Many')), [2, -1]);
    const my = async T => (await send(T, 'GET', '/Users/Me')), id = (await my(ana)).Id; await send(bo, 'POST', `/Users/${id}/Configuration`, { RememberAudioSelections: false }); is('nobody changes the switches of others', (await my(ana)).Configuration.RememberAudioSelections, true);
    await send(ana, 'POST', `/Users/${id}/Configuration`, { RememberAudioSelections: false, RememberSubtitleSelections: false }); is('switched off the way the web app does it', (await my(ana)).Configuration.RememberSubtitleSelections, false); await says(ana, '/Progress', 'Many', chosen(3, 4));
    is('switched off: not used', [both(await source(ana, 'Many')), (await page(ana, 'Many')).TrackChoices], [[1, -1], {}]); await sets(ana, {}); is('switched on again: what was chosen meanwhile was not kept', both(await page(ana, 'Many')), [2, -1]);

    await says(bo, '', 'Many', { AudioStreamIndex: 1, SubtitleStreamIndex: 4 }); await says(bo, '/Progress', 'Many', { AudioStreamIndex: 1, SubtitleStreamIndex: 4 }); is('an app without marks: how it begins is no choice', (await page(bo, 'Many')).TrackChoices, {});
    await says(bo, '/Progress', 'Many', { AudioStreamIndex: 3, SubtitleStreamIndex: 4 }); await says(bo, '/Stopped', 'Many', { AudioStreamIndex: 3, SubtitleStreamIndex: 4 }); is('a change while it plays is one', (await page(bo, 'Many')).TrackChoices, { Audio: { Carried: false, Index: 3 } });
    await says(bo, '', 'Other', { AudioStreamIndex: 1 }); await says(bo, '', 'Many', { AudioStreamIndex: 2 }); is('another film, or a new start, is none', [(await page(bo, 'Other')).TrackChoices, both(await page(bo, 'Many'))], [{}, [3, -1]]);

    // This server has no converter, and a browser only plays the first sound
    const b1 = await source(ana, 'Many', {}, browser); is('a player that cannot have it is told so: no other language in its place', [b1.why, b1.DefaultAudioStreamIndex, b1.SupportsDirectPlay, /the chosen one \(Swahili.*Choose the first one \(English/.test(b1.said)], ['NoCompatibleStream', 2, false, true]);
    await says(ana, '/Progress', 'Many', chosen(1)); is('with nothing against it, the first one plays', (await source(ana, 'Many', {}, browser)).why, undefined); await says(ana, '/Progress', 'Many', chosen(2));
    film('Third (2003)', ['eng', 'swa*'], []); await send(ana, 'POST', '/Library/Refresh'); for (let i = 0; i < 50 && !ids.Third; i++) { ids.Third = (await send(ana, 'GET', '/Items?recursive=true&includeItemTypes=Movie')).Items.find(f => f.Name === 'Third')?.Id; await rest(100); }
    const t = await source(ana, 'Third', {}, browser); is('nobody chose: the first one plays in place of the usual one, and is named', [t.why, t.DefaultAudioStreamIndex, t.SupportsDirectPlay, (await source(ana, 'Third')).DefaultAudioStreamIndex], [undefined, 1, true, 2]);
    await says(ana, '/Progress', 'Third', chosen(2, null, true)); const w = await source(ana, 'Third', {}, browser); is('one carried over from the episode before is only a wish: the first one plays, and is named', [w.why, w.DefaultAudioStreamIndex, w.SupportsDirectPlay, w.TrackChoices?.Audio, (await source(ana, 'Third')).DefaultAudioStreamIndex], [undefined, 1, true, { Carried: true, Index: 2 }, 2]);
    await says(ana, '/Progress', 'Third', chosen(2)); is('chosen by hand it is not', (await source(ana, 'Third', {}, browser)).why, 'NoCompatibleStream');
    is('but not when it was asked for now', (await source(ana, 'Many', { AudioStreamIndex: 2 }, browser)).why, 'NoCompatibleStream');
    if (ids.Pieces) { const n = (await page(ana, 'Pieces')).MediaStreams.filter(t => t.Type === 'Audio').map(t => t.Language); await says(ana, '/Progress', 'Pieces', chosen(2)); is('a film in pieces begins with it', [n, (await source(ana, 'Pieces')).TranscodingUrl?.split('?')[1]], [['eng', 'swa'], 'sound=1']); }

    await stop(); film('Many (2001)', ['swa', 'fra', 'eng*'], ['swaf', 'swa', 'eng']); film('Other (2002)', ['fra', 'eng*'], []); const now = new Date(); for (const f of ['Many (2001)', 'Other (2002)']) fs.utimesSync(`${M}/${f}.mkv`, now, new Date(now.getTime() + 5000)); await start();
    for (let i = 0; i < 50 && (await page(ana, 'Many')).DefaultAudioStreamIndex === 2; i++) await rest(100);
    is('after a restart, in a file with another order', both(await page(ana, 'Many')), [1, -1]); await says(ana, '/Progress', 'Many', chosen(null, 5)); is('forced ones are something else', both(await page(ana, 'Many')), [1, 5]);
    await says(ana, '/Progress', 'Many', chosen(2, null, true)); is('one carried over does not replace it', both(await page(ana, 'Many')), [1, 5]);
    await says(ana, '/Progress', 'Other', chosen(1, null, true)); is('but is kept where there was none', (await page(ana, 'Other')).TrackChoices, { Audio: { Carried: true, Index: 1 } });
    film('Other (2002)', ['eng*'], []); fs.utimesSync(`${M}/Other (2002).mkv`, now, new Date(now.getTime() + 9000)); await send(ana, 'POST', '/Library/Refresh'); for (let i = 0; i < 50 && (await page(ana, 'Other')).MediaStreams.length > 2; i++) await rest(100); is('a track that is gone', both(await page(ana, 'Other')), [1, -1]);
} finally { s?.kill(); fs.rmSync(W, { recursive: true }); }
console.log(bad ? bad + ' FAILED' : 'all passed'); process.exit(bad ? 1 : 0);
