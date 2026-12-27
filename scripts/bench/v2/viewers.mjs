// Real players: several copies of Chromium, each with a profile of its own, play one film from a server.
// usage: BENCH_PW=.. NODE_PATH=<folder with node_modules/puppeteer-core> node viewers.mjs '<json>'
//   { base, user, film (id), steps: [1,2,4,8], window (seconds a step is watched), single (test 5 only), method: "DirectPlay", profiles (folder), video (file for a recording of the first viewer, or null), wait (seconds for the first picture) }
// Prints one JSON object a line, each with `at` (ms since 1970). The last one is { event: "end" }.
import { createRequire } from 'node:module'; import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path';
const puppeteer = createRequire((process.env.NODE_PATH || os.homedir() + '/.local/share/jellyfin-dev/tools') + '/')('puppeteer-core');
const o = { steps: [1, 2, 4, 8], window: 25, method: 'DirectPlay', wait: 90, chrome: '/usr/bin/chromium-browser', ...JSON.parse(process.argv[2]) }, rest = ms => new Promise(z => setTimeout(z, ms));
const within = (p, s) => Promise.race([Promise.resolve(p).catch(() => 0), rest(s * 1000)]); // nothing that hangs may hold up the end
const say = (event, more = {}) => console.log(JSON.stringify({ event, at: Date.now(), ...more }));
const ask = async (m, q, d, device, token) => { const r = await fetch(o.base + q, { method: m, headers: { 'Content-Type': 'application/json', Authorization: `MediaBrowser Client="Bench viewer", Device="Laptop", DeviceId="${device}", Version="2"${token ? `, Token="${token}"` : ''}` }, body: d && JSON.stringify(d) }); if (!r.ok) throw Error(`${m} ${q.split('?')[0]}: ${r.status}`); const t = await r.text(); return t ? JSON.parse(t) : null; };
// Runs in every page: notes what the film element does
const hook = () => { const b = window.__b = { waits: 0, stalled: 0, starved: 0, pressed: 0, first: 0, frames: 0, target: null, sought: 0, seekAt: 0, error: null }; let v = null, last = 0, wall = 0;
    const ahead = v => { for (let i = 0; i < v.buffered.length; i++) if (v.buffered.start(i) <= v.currentTime + 0.2 && v.buffered.end(i) > v.currentTime) return v.buffered.end(i) - v.currentTime; return 0; };
    const frame = (n, i) => { b.frames++; if (b.pressed && !b.first && b.frames >= 2) b.first = performance.now(); if (b.target !== null && !b.sought && Math.abs(i.mediaTime - b.target) < 8) b.sought = performance.now(); v?.requestVideoFrameCallback(frame); };
    setInterval(() => { const e = document.querySelector('video'); if (e && e !== v) { v = e; b.frames = 0; v.requestVideoFrameCallback(frame); v.addEventListener('waiting', () => b.waits++); v.addEventListener('error', () => { b.error = v.error?.message || 'error'; }); }
        // How long the picture stands still although it should move; the pause of a jump is measured on its own.
        // `starved`: with nothing left to show, so the film came too slowly. The rest of `stalled` is a laptop that cannot keep up.
        const n = performance.now(); if (v && b.first && !v.paused && !v.seeking && !v.ended) { if (v.currentTime === last) { b.stalled += n - wall; if (ahead(v) < 0.5) b.starved += n - wall; } } last = v?.currentTime ?? 0; wall = n; }, 100); };
const read = p => p.evaluate(() => { const b = window.__b, v = document.querySelector('video'), q = v?.getVideoPlaybackQuality?.(); let ahead = 0; for (let i = 0; v && i < v.buffered.length; i++) if (v.buffered.start(i) <= v.currentTime + 0.2 && v.buffered.end(i) > v.currentTime) ahead = v.buffered.end(i) - v.currentTime;
    return { ...b, place: v?.currentTime ?? -1, length: v?.duration || 0, ahead, shown: q ? q.totalVideoFrames - q.droppedVideoFrames : 0, dropped: q?.droppedVideoFrames ?? 0, width: v?.videoWidth || 0, height: v?.videoHeight || 0 }; });
class Viewer {
    constructor(n) { this.n = n; this.device = `bench-viewer-${n}`; this.dir = path.join(o.profiles, `viewer-${n}`); }
    async open() {
        fs.rmSync(this.dir, { recursive: true, force: true }); fs.mkdirSync(this.dir, { recursive: true });
        const l = await ask('POST', '/Users/AuthenticateByName', { Username: o.user, Pw: process.env.BENCH_PW }, this.device); this.token = l.AccessToken; this.me = l.User.Id;
        const info = await ask('GET', '/System/Info/Public', null, this.device, this.token);
        this.b = await puppeteer.launch({ executablePath: o.chrome, headless: true, userDataDir: this.dir, protocolTimeout: 60000, args: ['--no-sandbox', '--mute-audio', '--no-first-run', '--autoplay-policy=no-user-gesture-required', '--disable-background-timer-throttling', '--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding', '--disable-background-networking', '--disable-features=CalculateNativeWinOcclusion,MediaRouter'] });
        this.p = (await this.b.pages())[0]; await this.p.setViewport({ width: 1280, height: 720 }); await this.p.evaluateOnNewDocument(hook);
        await this.p.evaluateOnNewDocument((c, d) => { localStorage.jellyfin_credentials ||= c; localStorage._deviceId2 ||= d; localStorage['enableAutoLogin'] ||= 'true'; }, JSON.stringify({ Servers: [{ Id: info.Id, Name: info.ServerName, ManualAddress: o.base, LocalAddress: o.base, LastConnectionMode: 2, manualAddressOnly: true, DateLastAccessed: Date.now(), UserId: this.me, AccessToken: this.token }] }), this.device);
        await this.p.goto(`${o.base}/web/#/home`, { timeout: 60000 }); await rest(1500); this.server = info.Id;
        await this.p.goto(`${o.base}/web/#/details?id=${o.film}&serverId=${info.Id}`); const t = Date.now(); while (!await this.find(false)) { if (Date.now() - t > 40000) throw Error('no Play button: ' + (await this.p.evaluate(() => location.hash + ' ' + document.body.innerText.slice(0, 200)))); await rest(200); } await rest(500);
    }
    // Both web apps have a button called Play or Resume; the page may hold a hidden one of another view
    find(press) { return this.p.evaluate(press => { const e = [...document.querySelectorAll('button, a')].find(e => e.offsetWidth && !e.disabled && /^(Play|Resume)\b/.test((e.getAttribute('aria-label') || e.title || e.innerText || '').trim())); if (e && press) { window.__b.pressed = performance.now(); e.click(); } return !!e; }, press); }
    async play() { if (!await this.find(true)) throw Error('Play is gone'); const t = Date.now(); for (;;) { const s = await read(this.p); if (s.first) return s.first - s.pressed; if (s.error) throw Error('the player says: ' + s.error); if (Date.now() - t > o.wait * 1000) throw Error('no picture'); await rest(100); } }
    async jump() { const s = await read(this.p); await this.p.evaluate(t => { const b = window.__b; b.target = t; b.sought = 0; b.seekAt = performance.now(); document.querySelector('video').currentTime = t; }, s.length / 2); const t = Date.now(); for (;;) { const s = await read(this.p); if (s.sought) return s.sought - s.seekAt; if (Date.now() - t > 60000) throw Error('no picture after the jump'); await rest(50); } }
    /** How the server says that it sends the film, for this viewer */
    async method() { for (let i = 0; i < 20; i++) { const s = (await ask('GET', '/Sessions', null, this.device, this.token)).find(s => s.DeviceId === this.device && s.NowPlayingItem); if (s?.PlayState?.PlayMethod) return s.PlayState.PlayMethod; await rest(500); } return null; }
    async close() { try { await within(this.p?.goto(o.base + '/web/#/home'), 5); await rest(300); await ask('POST', '/Sessions/Logout', null, this.device, this.token); } catch { /* the server may be gone */ } await within(this.b?.close(), 8); this.b?.process()?.kill('SIGKILL'); fs.rmSync(this.dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); }
}
// The place where a film was left would change the start
const forget = v => ask('POST', `/UserItems/${o.film}/UserData?userId=${v.me}`, { PlaybackPositionTicks: 0, Played: false }, v.device, v.token);
const all = [], video = o.video; let recording, failed = false;
// Nobody reads us any more (the program that started us is gone), or it takes far too long: end the browsers and stop.
// Without this, every message that cannot be written causes the next one, until the memory is full.
const give_up = () => { for (const v of all) try { v.b?.process()?.kill('SIGKILL'); } catch { /* gone already */ } process.exit(2); };
process.stdout.on('error', give_up); setTimeout(give_up, (o.most || 1200) * 1000).unref();
try {
    const one = new Viewer(1); all.push(one); await one.open(); await forget(one); await one.p.reload(); { const t = Date.now(); while (!await one.find(false) && Date.now() - t < 20000) await rest(200); } await rest(500);
    if (video) recording = await one.p.screencast({ path: video });
    say('begin', { step: 'film' }); const start = await one.play(); const how = await one.method(); await rest(4000); const jump = await one.jump(); await rest(4000); const s = await read(one.p);
    say('film', { start_ms: Math.round(start), jump_ms: Math.round(jump), method: how, stalled_ms: Math.round(s.stalled), starved_ms: Math.round(s.starved), dropped: s.dropped, shown: s.shown, size: `${s.width}x${s.height}` }); if (o.method && how !== o.method) throw Error(`the server sends the film as ${how}, not ${o.method}`);
    // Back to the beginning, so that the film does not end during the steps
    await one.p.evaluate(() => { document.querySelector('video').currentTime = 1; }); await rest(2000);
    if (!o.single) for (const n of o.steps) {
        const more = []; while (all.length < n) { const v = new Viewer(all.length + 1); all.push(v); more.push(v); } for (const v of more) await v.open();
        const starts = [], how = []; await Promise.all(more.map(async v => { starts.push(Math.round(await v.play())); how.push(await v.method()); })); if (o.method && how.some(h => h !== o.method)) throw Error(`the server sends the film as ${how}`);
        await rest(3000); const a = await Promise.all(all.map(v => read(v.p))); say('begin', { step: n }); let least = Infinity; const t = Date.now(); while (Date.now() - t < o.window * 1000) { await rest(1000); for (const x of await Promise.all(all.map(v => read(v.p)))) least = Math.min(least, x.ahead); }
        const z = await Promise.all(all.map(v => read(v.p))), d = k => z.map((x, i) => x[k] - a[i][k]); say('step', { viewers: n, starts_ms: starts, waits: d('waits').reduce((x, y) => x + y, 0), stalled_ms: d('stalled').map(Math.round), starved_ms: d('starved').map(Math.round), least_ahead_s: +least.toFixed(1), dropped: d('dropped').reduce((x, y) => x + y, 0), shown: d('shown').reduce((x, y) => x + y, 0), errors: z.map(x => x.error).filter(Boolean) });
    }
} catch (e) { failed = true; say('failed', { why: e.message.slice(0, 400) }); }
process.on('uncaughtException', e => say('note', { why: e.message }));
await within(all[0]?.p?.goto(o.base + '/web/#/home'), 5); await rest(500); if (all[0]?.token) await within(forget(all[0]), 5); await within(recording?.stop(), 10); await Promise.all(all.map(v => v.close())); say('end', { failed }); process.exit(failed ? 1 : 0);
