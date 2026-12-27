// Tapping the film in the web player shows and hides the controls, wherever the finger is: on a phone, upright and on its side, and on a tablet.
// usage: NODE_PATH=<folder with puppeteer-core> check-player-tap.mjs <server program> <web build> <film folder> <picture folder>
import { createRequire } from 'node:module'; import { spawn } from 'node:child_process'; import fs from 'node:fs'; import os from 'node:os';
process.env.UPDATE_FILE ??= 'http://127.0.0.1:9/'; // tests ask GitHub nothing
const puppeteer = createRequire(process.env.NODE_PATH + '/')('puppeteer-core');
const [, , PROGRAM, WEB, FILM, OUT] = process.argv, rest = ms => new Promise(z => setTimeout(z, ms)), port = 8091, U = `http://localhost:${port}`;
let bad = 0; const is = (n, ok, more = '') => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : JSON.stringify(more)?.slice(0, 400)); };
const W = fs.mkdtempSync(os.homedir() + '/.local/share/jellyfin-dev/check-'), D = W + '/data', F = W + '/Films/Minute (2020)'; fs.mkdirSync(OUT, { recursive: true }); fs.mkdirSync(D); fs.mkdirSync(F, { recursive: true }); fs.linkSync(FILM + '/minute.mp4', F + '/Minute (2020).mp4');
fs.writeFileSync(D + '/config.json', JSON.stringify({ port, discovery: false, libraries: [{ name: 'Films', kind: 'movies', path: W + '/Films' }] })); await new Promise(z => { const a = spawn(PROGRAM, ['--data', D, '--add-user', 'boss']); a.stdin.end('pw12\n'); a.on('exit', z); });
const server = spawn(PROGRAM, ['--data', D, '--web', WEB], { env: { ...process.env, MODULE_ROOTS: W, TMDB_API: 'http://127.0.0.1:9' }, stdio: 'ignore' }); await rest(1200);
const b = await puppeteer.launch({ executablePath: '/usr/bin/chromium-browser', headless: true, args: ['--no-sandbox', '--host-resolver-rules=MAP *.gstatic.com ~NOTFOUND', '--disable-gpu', '--mute-audio', '--autoplay-policy=no-user-gesture-required'] });
const send = async (m, q, d, t) => (await fetch(U + q, { method: m, headers: { 'Content-Type': 'application/json', Authorization: `MediaBrowser Client="t", Device="t", DeviceId="t", Version="1"${t ? `, Token="${t}"` : ''}` }, body: d && JSON.stringify(d) })).json();
const until = async (f, n = 60) => { for (let i = 0; i < n; i++) { try { const v = await f(); if (v) return v; } catch { /* the page is changing */ } await rest(200); } return false; };
try {
    const a = await send('POST', '/Users/AuthenticateByName', { Username: 'boss', Pw: 'pw12' }), film = await until(async () => (await send('GET', `/Items?userId=${a.User.Id}&recursive=true&includeItemTypes=Movie`, null, a.AccessToken)).Items[0]);
    for (const [name, width, height] of [['phone', 390, 762], ['phone on its side', 762, 390], ['tablet', 1024, 768]]) {
        const ctx = await b.createBrowserContext(), p = await ctx.newPage(); await p.setUserAgent('Mozilla/5.0 (Linux; Android 11; SM-A205F) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36'); await p.setViewport({ width, height, isMobile: true, hasTouch: true }); p.on('pageerror', e => is('no page error', false, e.message));
        await p.evaluateOnNewDocument(k => { localStorage.jellyfin_credentials = k; localStorage.enableAutoLogin = 'true'; }, JSON.stringify({ Servers: [{ Id: a.ServerId, Name: 'Attic', AccessToken: a.AccessToken, UserId: a.User.Id, ManualAddress: U, LastConnectionMode: 2, DateLastAccessed: Date.now() }] }));
        await p.goto(`${U}/web/#/details?id=${film.Id}&serverId=${a.ServerId}`, { waitUntil: 'domcontentloaded' }); await until(() => p.evaluate(() => { const e = [...document.querySelectorAll('button')].find(e => e.offsetWidth && /^(Play|Resume)/.test((e.innerText || e.title || e.ariaLabel || '').trim())); e?.click(); return !!e; }));
        is(name + ': plays', await until(() => p.evaluate(() => document.querySelector('.htmlvideoplayer')?.currentTime > 0.5), 90));
        const box = await p.evaluate(() => { const r = document.querySelector('#videoOsdPage').getBoundingClientRect(); return [r.top, r.left, r.width, r.height].map(Math.round); }); is(name + ': the page covers the film', box[0] <= 0 && box[1] <= 0 && box[2] >= width && box[3] >= height, box);
        const shown = () => p.evaluate(() => { const e = document.querySelector('.videoOsdBottom'); return !!e && !/hide|hidden/.test(e.className) && getComputedStyle(e).opacity > 0.5; });
        for (const [where, x, y] of [['the middle', 0.5, 0.5], ['a third down', 0.5, 0.33], ['two thirds down, at the left', 0.12, 0.62]]) {
            is(`${name}: controls go away by themselves`, await until(async () => !await shown(), 60)); await rest(600); await p.touchscreen.tap(width * x, height * y); is(`${name}: a tap on ${where} shows the controls`, await until(shown, 12)); if (y === 0.5) await p.screenshot({ path: `${OUT}/tap-${width}.png` });
        }
        is(name + ': the page does not scroll', await p.evaluate(() => document.documentElement.scrollHeight <= innerHeight + 1), await p.evaluate(() => [document.documentElement.scrollHeight, innerHeight])); await ctx.close();
    }
} catch (e) { is('the test runs to its end', false, e.stack); } finally { await b.close(); server.kill(); await rest(300); fs.rmSync(W, { recursive: true, force: true }); }
console.log(bad ? `${bad} FAILED` : 'all passed'); process.exit(bad ? 1 : 0);
