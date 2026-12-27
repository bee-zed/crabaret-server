// The buttons for the previous and the next episode in the web player, in a real browser with two seasons made of our own film.
// usage: NODE_PATH=<folder with puppeteer-core> check-previous.mjs <server program> <web build> <film folder> <picture folder>
import { createRequire } from 'node:module'; import { spawn } from 'node:child_process'; import fs from 'node:fs'; import os from 'node:os';
process.env.UPDATE_FILE ??= 'http://127.0.0.1:9/'; // tests ask GitHub nothing
const puppeteer = createRequire(process.env.NODE_PATH + '/')('puppeteer-core');
const [, , PROGRAM, WEB, FILM, OUT] = process.argv, rest = ms => new Promise(z => setTimeout(z, ms)), port = 8085, U = `http://localhost:${port}`;
let bad = 0; const is = (n, ok, more = '') => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : JSON.stringify(more)?.slice(0, 400)); };
const W = fs.mkdtempSync(os.homedir() + '/.local/share/jellyfin-dev/check-'), D = W + '/data', KEY = 'example-key-123'; fs.mkdirSync(OUT, { recursive: true }); fs.mkdirSync(D); for (const [s, e] of [[1, 1], [1, 2], [1, 3], [2, 1], [2, 2]]) { const f = `${W}/Shows/Bunny (2008)/Season 0${s}`; fs.mkdirSync(f, { recursive: true }); fs.linkSync(FILM + '/minute.mp4', `${f}/Bunny S0${s}E0${e}.mp4`); }
fs.writeFileSync(D + '/config.json', JSON.stringify({ port, discovery: false, serverName: 'Attic', libraries: [{ name: 'Shows', kind: 'tvshows', path: W + '/Shows' }] }), { mode: 0o644 }); const file = () => fs.readFileSync(D + '/config.json', 'utf8');
await new Promise(z => { const a = spawn(PROGRAM, ['--data', D, '--add-user', 'boss']); a.stdin.end('pw12\n'); a.on('exit', z); });
// TMDB_API points nowhere: nothing is asked online
const server = spawn(PROGRAM, ['--data', D, '--web', WEB], { env: { ...process.env, MODULE_ROOTS: W, MODULE_SECRET: 'ab'.repeat(32), TMDB_API: 'http://127.0.0.1:9' }, stdio: 'ignore' }); await rest(1200);
const b = await puppeteer.launch({ executablePath: '/usr/bin/chromium-browser', headless: true, args: ['--no-sandbox', '--host-resolver-rules=MAP *.gstatic.com ~NOTFOUND', '--disable-gpu', '--mute-audio'] });
const send = async (m, q, d, t) => { const r = await fetch(U + q, { method: m, headers: { 'Content-Type': 'application/json', Authorization: `MediaBrowser Client="t", Device="t", DeviceId="t", Version="1"${t ? `, Token="${t}"` : ''}` }, body: d && JSON.stringify(d) }), x = await r.text(); let j; try { j = JSON.parse(x); } catch { j = x; } return { s: r.status, j }; };
const login = (Username, Pw) => send('POST', '/Users/AuthenticateByName', { Username, Pw });
try {
    const p = await b.newPage(); await p.setViewport({ width: 1200, height: 820 }); p.on('pageerror', e => is('no page error', false, e.message));
    const until = async (f, n = 50) => { for (let i = 0; i < n; i++) { const v = await f(); if (v) return v; await rest(200); } return false; }, text = () => p.evaluate(() => document.body.innerText), pic = n => p.screenshot({ path: `${OUT}/previous-${n}.png` });
    const press = async (t, sel = 'button, a') => is('press ' + t, await until(() => p.evaluate((t, sel) => { const e = [...document.querySelectorAll(sel)].filter(e => e.offsetWidth && !e.disabled && [e.innerText.trim(), e.getAttribute('aria-label'), e.title].includes(t)).pop(); e?.click(); return !!e; }, t, sel)));
    const input = l => p.evaluateHandle(l => [...document.querySelectorAll('label')].filter(e => e.innerText.replace(/[\s*]+$/, '') === l).map(e => document.getElementById(e.htmlFor)).pop(), l);
    const fill = async (l, v) => { const h = await until(async () => (await input(l)).asElement()); if (!h) return is('field ' + l, false, await text()); await h.click({ clickCount: 3 }); await p.keyboard.press('Backspace'); if (v) await h.type(v); };
    await p.goto(U + '/web/'); await p.waitForSelector('#txtManualName', { timeout: 30000, visible: true }); is('the field is called Username', /Username/.test(await text()), await text()); await p.type('#txtManualName', 'boss'); await p.type('#txtManualPassword', 'pw12'); await p.keyboard.press('Enter');
    const who = await until(() => p.evaluate(() => { const s = JSON.parse(localStorage.jellyfin_credentials || '{}').Servers?.[0]; return s?.AccessToken && { t: s.AccessToken, u: s.UserId, s: s.Id }; }), 80); is('signed in', who); await rest(1500);
    const eps = (await until(async () => { const v = (await send('GET', `/Items?userId=${who.u}&recursive=true&includeItemTypes=Episode&sortBy=ParentIndexNumber,IndexNumber`, null, who.t)).j.Items; return v?.length === 5 && v; })), name = e => `S${e.ParentIndexNumber}E${e.IndexNumber}`; is('five episodes', eps, eps);
    const now = async () => { const s = (await send('GET', '/Sessions', null, who.t)).j.find(s => s.NowPlayingItem); return s && name(s.NowPlayingItem); }, at = () => p.evaluate(() => { const v = document.querySelector('.htmlvideoplayer'); return v && v.readyState > 2 ? v.currentTime : -1; });
    const button = c => p.evaluate(c => { const e = document.querySelector('.' + c); return { shown: !!e && !e.classList.contains('hide'), off: e?.disabled }; }, c), click = c => p.evaluate(c => document.querySelector('.' + c).click(), c), on = async n => await until(async () => await now() === n && await at() > 0.2, 75);
    const seek = async s => { await p.evaluate(s => { document.querySelector('.htmlvideoplayer').currentTime = s; }, s); await until(async () => await at() > s); };
    const first = eps.find(e => name(e) === 'S2E1'); await p.goto(`${U}/web/#/details?id=${first.Id}&serverId=${who.s}`); await rest(1500);
    is('play', await until(() => p.evaluate(() => { const e = [...document.querySelectorAll('button')].find(e => e.offsetWidth && /^(Play|Resume)/.test((e.innerText || e.title || e.ariaLabel || '').trim())); e?.click(); return !!e; }))); is('plays S2E1', await on('S2E1'), await now());
    await seek(20); is('previous can be pressed', JSON.stringify(await button('btnPreviousTrack')) === '{"shown":true,"off":false}', await button('btnPreviousTrack')); await p.mouse.move(600, 400); await rest(400); await pic('1-middle');
    await click('btnPreviousTrack'); is('one press at 20 s goes to the episode before, in the other season', await on('S1E3'), [await now(), await at()]); is('from its start', await at() < 15, await at());
    await seek(20); await p.keyboard.down('Shift'); await p.keyboard.press('P'); await p.keyboard.up('Shift'); is('the same with Shift+P', await on('S1E2'), await now()); await click('btnPreviousTrack'); is('to the first', await on('S1E1'), await now());
    is('no previous at the first', await until(async () => (await button('btnPreviousTrack')).off), await button('btnPreviousTrack')); is('but a next', !(await button('btnNextTrack')).off); await pic('2-first');
    for (const n of ['S1E2', 'S1E3', 'S2E1', 'S2E2']) { await click('btnNextTrack'); is('next: ' + n, await on(n), await now()); } is('no next at the last', await until(async () => (await button('btnNextTrack')).off), await button('btnNextTrack'));
} finally { await b.close(); server.kill(); await rest(300); fs.rmSync(W, { recursive: true, force: true }); }
console.log(bad ? `${bad} FAILED` : 'all passed'); process.exit(bad ? 1 : 0);
