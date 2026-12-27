// The version that apps ask for, the search for a newer version, and the lists of licences: the server's rules, the web app at two widths, light and dark, and the phone app's screens.
// GitHub is played by fake-updates.mjs. usage: NODE_PATH=<folder with puppeteer-core> check-updates.mjs <server program> <web build> <picture folder>
import { createRequire } from 'node:module'; import { spawn } from 'node:child_process'; import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path'; import { fileURLToPath } from 'node:url'; import { serve } from './fake-updates.mjs';
const puppeteer = createRequire(process.env.NODE_PATH + '/')('puppeteer-core');
const [, , PROGRAM, WEB, OUT] = process.argv, rest = ms => new Promise(z => setTimeout(z, ms)), port = 8092, U = `http://localhost:${port}`, TOKEN = 'test-token-0123456789', UI = path.join(path.dirname(fileURLToPath(import.meta.url)), '../android/app/src/main/assets');
let bad = 0; const is = (n, ok, more = '') => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : JSON.stringify(more)?.slice(0, 500)); };
const HERE = /^version = "(.*)"/m.exec(fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), '../Cargo.toml'), 'utf8'))[1], NEWER = '9.1.0';
const W = fs.mkdtempSync(os.homedir() + '/.local/share/jellyfin-dev/check-'), D = W + '/data'; fs.mkdirSync(OUT, { recursive: true }); fs.mkdirSync(D); fs.writeFileSync(D + '/config.json', JSON.stringify({ port, discovery: false, libraries: [] }));
const git = await serve(8093, HERE);
let server, said = '';
const stop = async () => { const s = server; server = null; if (s) { const end = new Promise(z => s.on('exit', z)); s.kill(); await end; } };
const start = async (env = {}) => { await stop(); said = ''; server = spawn(PROGRAM, ['--data', D, '--web', WEB], { env: { ...process.env, MODULE_TOKEN: TOKEN, MODULE_ROOTS: W, TMDB_API: 'http://127.0.0.1:9', UPDATE_FILE: 'http://127.0.0.1:8093/file', ...env } }); server.stdout.on('data', x => { said += x; }); server.stderr.on('data', x => { said += x; }); for (let i = 0; i < 50; i++) { try { if ((await fetch(U + '/health')).ok) return; } catch { /* not yet */ } await rest(100); } throw new Error('the server does not start'); };
let device = 0; const send = async (m, q, d, token) => { const r = await fetch(U + q, { method: m, headers: { 'Content-Type': 'application/json', Authorization: `MediaBrowser Client="t", Device="t", DeviceId="${token ? "t" : ++device}", Version="1"${token ? `, Token="${token}"` : ''}` }, body: d && JSON.stringify(d) }), x = await r.text(); let j; try { j = JSON.parse(x); } catch { j = x; } return { s: r.status, j }; };
const hub = async (m, q, d) => { const r = await fetch(U + '/_module/' + q, { method: m, headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + TOKEN }, body: d && JSON.stringify(d) }), x = await r.text(); let j; try { j = JSON.parse(x); } catch { j = x; } return { s: r.status, j }; };
const until = async (f, n = 60) => { for (let i = 0; i < n; i++) { try { const v = await f(); if (v) return v; } catch { /* the page is changing */ } await rest(200); } return false; };
const file = n => JSON.parse(fs.readFileSync(`${D}/${n}.json`, 'utf8'));
const b = await puppeteer.launch({ executablePath: '/usr/bin/chromium-browser', headless: true, args: ['--no-sandbox', '--host-resolver-rules=MAP *.gstatic.com ~NOTFOUND', '--disable-gpu', '--allow-file-access-from-files'] });
let ctx, p;
try {
    // the server
    await start();
    const v = await send('GET', '/Crabaret/Version'); is('version, without a sign-in', v.s === 200 && Object.keys(v.j).sort().join() === 'Api,OldestApi,Platform,Version' && v.j.Version === HERE && v.j.Api >= 2 && v.j.OldestApi === 1 && v.j.Platform === 'linux', v);
    await hub('POST', 'users', { username: 'boss', password: 'pw1234' });
    const login = async (Username, Pw) => (await send('POST', '/Users/AuthenticateByName', { Username, Pw })).j; const boss = (await login('boss', 'pw1234')).AccessToken;
    await send('POST', '/Users/New', { Name: 'kim', Password: 'pw1234' }, boss); const kim = (await login('kim', 'pw1234')).AccessToken; is('two people', !!boss && !!kim);
    for (const m of ['GET', 'POST']) { is(m + ' not without a sign-in', (await send(m, '/Crabaret/Update')).s === 401); is(m + ' not for an ordinary user', (await send(m, '/Crabaret/Update', null, kim)).s === 403); }
    // The web app asks this to see whether a saved sign-in still counts, and signs people out when it is refused
    const info = async t => { const r = await send('GET', '/System/Info', null, t); return [r.s, r.j?.Id?.length, JSON.stringify(r.j).includes(W)].join(); }; is('system information: everybody signed in, folders only for administrators', await info(boss) === '200,32,true' && await info(kim) === '200,32,false' && (await send('GET', '/System/Info')).s === 401, [await info(boss), await info(kim)]);
    is('nobody has asked GitHub', git.asked.length === 0, git.asked);
    const look = async (answer, m = 'POST') => { git.now.answer = answer; return (await send(m, '/Crabaret/Update', null, boss)).j; };
    let r = await look('x', 'GET'); is('before the first look', r.Supported && r.On && r.Version === HERE && r.CheckedAt === null && !r.IsNewer && r.Newest === null && r.Problem === null, r);
    r = await look(404); is('no file there: said plainly', r.Problem === 'No update information was found.' && !r.IsNewer, r);
    r = await look('same'); is('the same version', !r.IsNewer && !r.Problem && r.CheckedAt > Date.now() - 5000, r);
    r = await look('older'); is('an older version', !r.IsNewer && !r.Problem && r.Newest === null, r);
    const strange = 'The update information is not valid, so it was ignored.';
    for (const x of ['garbage', 'too-large', 'other-host', 'other-notes', 'sent-away', 'in-circles']) { r = await look(x); is(x, r.Problem === strange && !r.IsNewer, r); }
    r = await look('busy'); is('GitHub is busy', /did not give/.test(r.Problem), r);
    r = await look('cut'); is('cut off', /could not be reached/.test(r.Problem), r);
    r = await look('newer'); is('a newer version', r.IsNewer && r.Newest === NEWER && r.Notes === `https://github.com/bee-zed/crabaret/releases/tag/v${NEWER}` && !r.Problem, r);
    r = await look('sent-on'); is('through a redirect', r.IsNewer && r.Newest === NEWER, r);
    r = await look('garbage'); is('what was found stays when a later look fails', r.IsNewer && r.Problem === strange, r);
    is('the phone app gets the same', (await hub('GET', 'status')).j.update.Newest === NEWER && (await hub('POST', 'update')).j.Problem === strange);
    const t = Date.now(); r = await look('slow'); is('no answer: ends within 25 seconds', /could not be reached/.test(r.Problem) && Date.now() - t < 25000, [r, Date.now() - t]);
    const all = [...new Set(git.asked.flatMap(a => [a.method + ' ' + a.url, ...Object.entries(a.headers).filter(([k]) => k !== 'host').map(h => h.join(': '))]))]; is('nothing about this server is sent', all.every(x => /^(GET \/\S*|user-agent: media-server|accept: \*\/\*|accept-encoding: gzip|connection: close)$/.test(x)), all); console.log('     sent:', all.join(' | '));
    // by itself
    git.now.answer = 'newer'; const asked = () => { const n = git.asked.length; git.asked.length = 0; return n; };
    fs.rmSync(D + '/update.json'); asked(); await start({ UPDATE_WAIT: '1' }); await rest(5000); is('looks by itself, once', asked() === 1, said); is('kept for the next start', file('update').version === NEWER);
    const next = file('update').next - Date.now() / 1000; is('the next time is in 24 to 26 hours', next > 86300 && next < 93700, next);
    await start({ UPDATE_WAIT: '1' }); await rest(3000); is('not again after a new start', asked() === 0); is('and still knows it', (await send('GET', '/Crabaret/Update', null, boss)).j.IsNewer);
    const due = () => fs.writeFileSync(D + '/update.json', JSON.stringify({ ...file('update'), next: 5 }));
    await stop(); due(); git.now.answer = 404; await start({ UPDATE_WAIT: '1' }); await rest(3000); is('a day later it looks', asked() === 1); r = (await send('GET', '/Crabaret/Update', null, boss)).j; is('a look by itself fails in silence', r.Problem === null && !/update|github/i.test(said), [r, said]);
    is('switched off', (await send('POST', '/Crabaret/Settings', { checkUpdates: false }, boss)).s === 200 && file('config').checkUpdates === false && !(await send('GET', '/Crabaret/Update', null, boss)).j.On);
    await stop(); due(); await start({ UPDATE_WAIT: '1' }); await rest(3000); is('then it does not look', asked() === 0); await look('newer'); is('but by hand it does', asked() === 1);
    await start({ UPDATE_FILE: 'http://127.0.0.1:9/' }); r = await look(''); is('no network', /could not be reached/.test(r.Problem), r);
    await start({ UPDATE_CHECK: 'off', UPDATE_WAIT: '1' }); await rest(2500); const off = await send('POST', '/Crabaret/Update', null, boss); is('from a store: no looking at all', asked() === 0 && off.s === 400 && !(await send('GET', '/Crabaret/Update', null, boss)).j.Supported, off);
    // the web app
    await send('POST', '/Crabaret/Settings', { checkUpdates: true }, boss); fs.rmSync(D + '/update.json'); await start();
    const text = () => p.evaluate(() => document.body.innerText), pic = n => p.screenshot({ path: `${OUT}/${n}.png` }), sees = async (n, re) => is(n, await until(async () => re.test(await text())), (await text()).slice(-900));
    const press = async (t, sel = 'button') => is('press ' + t, await until(() => p.evaluate((t, sel) => { const e = [...document.querySelectorAll(sel)].filter(e => e.offsetWidth && !e.disabled && (e.innerText.trim() === t || e.innerText.trim().startsWith(t + '\n'))).pop(); if (e) { e.scrollIntoView({ block: 'center' }); e.click(); } return !!e; }, t, sel)));
    const fits = async n => { const r = await p.evaluate(() => document.documentElement.scrollWidth > innerWidth ? 'the page is wider' : [...document.querySelectorAll('button, p, label, .MuiAlert-root')].filter(e => e.offsetWidth).map(e => [e.getBoundingClientRect(), e.innerText]).filter(([r]) => r.right > innerWidth + 1 || r.left < -1).map(x => x[1])[0] || ''); is(n + ': nothing is cut off', !r, r); };
    const small = async n => { const r = await p.evaluate(() => [...document.querySelectorAll('main button, #page button')].filter(e => e.offsetWidth && /Check now|Install|Cancel|Download/.test(e.innerText)).map(e => [e.innerText, e.getBoundingClientRect().height]).filter(x => x[1] < 36)); is(n + ': buttons are large enough', !r.length, r); };
    const visit = async (width, dark, name, change) => {
        await ctx?.close(); ctx = await b.createBrowserContext(); p = await ctx.newPage(); await p.setViewport({ width, height: width < 500 ? 800 : 900 }); p.on('pageerror', e => is('no page error', false, e.message));
        const a = await login(name, 'pw1234'), keep = JSON.stringify({ Servers: [{ Id: a.ServerId, Name: 'Attic', AccessToken: a.AccessToken, UserId: a.User.Id, ManualAddress: U, LastConnectionMode: 2, DateLastAccessed: Date.now() }] });
        await p.evaluateOnNewDocument((k, u, t) => { localStorage.jellyfin_credentials = k; localStorage.enableAutoLogin = 'true'; localStorage[u + '-appTheme'] = t; }, keep, a.User.Id, dark ? 'dark' : 'light');
        if (change) { await p.setRequestInterception(true); p.on('request', async q => { if (!/\/Crabaret\/Update$/.test(q.url())) return q.continue(); const x = await change(q); q.respond(x); }); }
    };
    const open = async at => { await p.goto(`${U}/web/#${at}`, { waitUntil: 'domcontentloaded', timeout: 60000 }); };
    for (const w of [1200, 390]) for (const dark of [true, false]) {
        const n = `${w}-${dark ? 'dark' : 'light'}`; fs.rmSync(D + '/update.json', { force: true }); await start(); git.now.answer = 404;
        await visit(w, dark, 'boss'); await open('/dashboard/settings'); await sees(n + ' says where it stands', new RegExp(`Updates\\s+This server has version ${HERE.replaceAll('.', '\\.')}\\. It has not looked for a newer version yet\\.`)); await sees('says what the look tells GitHub', /sees your internet address/);
        await press('Check now'); await sees('nothing found: said plainly', /No update information was found\./); await fits(n + ' problem'); await small(n); await rest(300); await pic(`1-problem-${n}`);
        git.now.answer = 'same'; await press('Check now'); await sees('the newest', /No newer version was found\. Last looked: /); is('the warning is gone', !/No update information/.test(await text()));
        git.now.answer = 'newer'; await press('Check now'); await sees('newer', new RegExp(`Version ${NEWER} is available\\. This server has ${HERE}`)); is('words for a computer', /With Docker, get the new image/.test(await text()));
        const l = await p.evaluate(() => { const a = [...document.querySelectorAll('a')].find(a => /What is new, and download/.test(a.innerText)); return [a?.href, a?.target, a?.rel]; }); is('link to the release', l[0] === `https://github.com/bee-zed/crabaret/releases/tag/v${NEWER}` && l[1] === '_blank' && /noopener/.test(l[2]), l); await fits(n + ' newer'); await rest(300); await pic(`2-newer-${n}`);
        await press('Look for updates once a day', 'label'); is('switched off', await until(() => file('config').checkUpdates === false)); await rest(500); await press('Look for updates once a day', 'label'); is('and on', await until(() => file('config').checkUpdates === true));
        await open('/mypreferencesabout'); await sees(n + ' About', new RegExp(`Version ${HERE}[^]*GNU General Public License[^]*github\\.com/bee-zed/crabaret`)); await rest(300); await fits(n + ' about'); await pic(`3-about-${n}`);
        await press('Parts of this web app'); await sees('the parts, with their texts', /react-dom \d[^]*Permission is hereby granted/); await sees('the typeface', /@fontsource-variable\/inter[^]*SIL OPEN FONT LICENSE/i); await fits(n + ' parts'); await rest(400); await pic(`4-parts-${n}`);
    }
    await visit(390, true, 'kim'); await open('/mypreferencesmenu'); await press('About', 'a'); await press('GNU GPL, version 3'); await sees('ordinary user: About, and the GPL', /GNU GENERAL PUBLIC LICENSE\s+Version 3/); await press('GNU GPL, version 2'); await sees('version 2 too', /Version 2, June 1991/);
    for (const [platform, re] of [['android', /open the Crabaret Server app on the phone that runs the server, then Phone options, Updates/], ['windows', /install it over the present version\.(?! With Docker)/]]) { await visit(390, true, 'boss', async () => ({ contentType: 'application/json', headers: { 'Access-Control-Allow-Origin': '*' }, body: JSON.stringify({ ...await look('newer'), Platform: platform }) })); await open('/dashboard/settings'); await sees('words for ' + platform, re); await rest(300); await pic('5-' + platform); }
    await visit(390, true, 'boss', async () => ({ status: 404, body: '' })); await open('/dashboard/settings'); await sees('a server from before', /Port/); await rest(800); is('has no such part', !/Updates/.test(await text()));
    // the phone app's screens
    fs.rmSync(D + '/update.json'); await start(); git.now.answer = 404;
    const about = JSON.parse(fs.readFileSync(UI + '/modules/media/module.json', 'utf8')), settings = () => { const c = file('config'); return Object.fromEntries(about.settings.map(s => [s.key, c[s.key] ?? s.default])); };
    const java = { updates: { here: HERE, newest: '', notes: '', size: 0, at: 0, state: 'idle', percent: 0, problem: '', mayInstall: false } }; let calls = [], playing = [], on = true;
    for (const [w, light] of [[390, false], [390, true], [1200, false]]) {
        const n = `app-${w}-${light ? 'light' : 'dark'}`; Object.assign(java.updates, { newest: '', at: 0, state: 'idle', percent: 0, problem: '', mayInstall: false }); playing = []; on = true; calls = [];
        await ctx.close(); ctx = await b.createBrowserContext(); p = await ctx.newPage(); await p.setViewport({ width: w, height: 800 }); p.on('pageerror', e => is('no error in the phone app', false, e.message));
        await p.exposeFunction('java', async (what, t) => { const a = JSON.parse(t); calls.push(what); switch (what) {
            case 'state': return { ok: true, v: { version: 'Crabaret Server ' + HERE, theme: light ? 'light' : 'dark', may: { files: true, battery: true, notifications: true }, device: { address: '192.168.1.2', battery: 80, celsius: 30, freeBytes: 5e9 }, settings: {}, held: '', converting: null, ...java, modules: [{ about, settings: settings(), state: on ? 'running' : 'stopped', problem: '', since: 0, port, wanted: on }] } };
            case 'ask': { const r = await hub(a.method, a.path.replace('/_module/', ''), a.body); if (r.j?.update) r.j.playing = playing; return r.s < 400 ? { ok: true, v: r.j || null } : { ok: false, v: r.j?.error || 'The server answered ' + r.s }; }
            case 'save': fs.writeFileSync(D + '/config.json', JSON.stringify({ ...file('config'), ...a.settings })); return { ok: true, v: false };
            case 'updateCheck': if (git.now.answer === 404) return { ok: false, v: 'No update information was found.' }; Object.assign(java.updates, { newest: NEWER, notes: 'https://github.com/bee-zed/crabaret/releases/tag/v' + NEWER, size: 12e6, at: Date.now() }); return { ok: true, v: null };
            case 'updateLoad': Object.assign(java.updates, { state: 'loading', percent: 40, problem: '' }); return { ok: true, v: null };
            case 'updateCancel': java.updates.state = 'idle'; return { ok: true, v: null };
            case 'updateInstall': java.updates.state = 'asking'; return { ok: true, v: null };
            case 'licence': return { ok: true, v: `Text of ${a.name}` };
            default: return { ok: true, v: null }; } });
        await p.evaluateOnNewDocument(() => { window.Hub = { call: (id, what, args) => { window.java(what, args).then(r => window.app.answer(id, r.ok, r.v), e => window.app.answer(id, false, e.message)); } }; });
        await p.goto('file://' + path.resolve(UI) + '/ui/index.html' + (light ? '#light' : '#dark')); await sees(n + ' home', /Phone options/); is('nothing about updates at home', !/is available/.test(await text()));
        await press('Phone options'); await sees('where it stands', new RegExp(`Updates\\s+Version ${HERE}\\s+Not looked for a newer version yet`, 'i')); await press('Check now'); await sees('nothing found: said plainly', /No update information was found\./); await fits(n);
        git.now.answer = 'newer'; await press('Check now'); await sees('newer', new RegExp(`Download and install\\s+Version ${NEWER}, 12 MB\\. You have ${HERE}`)); await rest(300); await p.evaluate(() => [...document.querySelectorAll('h2')].find(e => /updates/i.test(e.innerText)).scrollIntoView()); await fits(n + ' newer'); await small(n); await pic(`6-newer-${n}`);
        await press('Download and install'); await sees('the permission is explained', /Android asks for this once/); await rest(300); await pic(`7-permission-${n}`); await press('Open settings'); is('opens the setting', await until(() => calls.includes('allow')));
        java.updates.mayInstall = true; playing = [{ user: 'Kim', device: 'TV', title: 'Blue Hour', series: null, paused: false }]; await p.evaluate(() => window.app.shown(true)); await rest(600);
        await press('Download and install'); await sees('says that the server stops, and who watches', /The server stops for a moment and starts again by itself\.\s+Kim is watching Blue Hour\. This will be interrupted\./); await rest(300); await fits(n + ' sheet'); await pic(`8-ask-${n}`); is('nothing has begun yet', !calls.includes('updateLoad'));
        await press('Cancel', '#sheet button'); await rest(300); is('still nothing', !calls.includes('updateLoad')); await press('Download and install'); await press('Download', '#sheet button'); await sees('progress', new RegExp(`Downloading version ${NEWER}\\s+40%`)); await fits(n + ' loading'); await small(n + ' loading'); await pic(`9-loading-${n}`);
        await press('Cancel', '#page button'); await sees('cancelled', /Download and install/); is('nothing is installed', !calls.includes('updateInstall'));
        await press('Download and install'); await press('Download', '#sheet button'); await sees('again', /Downloading/); java.updates.state = 'ready'; is('goes on to Android by itself', await until(() => calls.includes('updateInstall'))); await sees('Android asks', /Android asks whether to install it\./);
        Object.assign(java.updates, { state: 'idle', problem: 'The downloaded file is not the right one, so it was deleted.' }); await sees('a problem in words', /is not the right one, so it was deleted/); await fits(n + ' problem');
        calls = []; java.updates.state = 'ready'; await sees('ready from before', new RegExp(`Version ${NEWER} is downloaded`)); await rest(1500); is('without a press nothing is installed', !calls.includes('updateInstall')); java.updates.state = 'idle';
        await press('Look for updates once a day'); is('the same switch as in the web app', await until(async () => file('config').checkUpdates === false && !(await send('GET', '/Crabaret/Update', null, boss)).j.On)); await press('Look for updates once a day'); await until(() => file('config').checkUpdates === true);
        await p.evaluate(() => window.app.back()); await sees('home tells it', new RegExp(`Version ${NEWER} is available`)); await rest(400); await pic(`10-home-${n}`);
        on = false; await press('Phone options'); await sees('also when the server is stopped', /Download and install/); on = true;
        await press('Licences and source code'); await sees('licences', /GNU GPL, version 3[^]*Parts of this app[^]*Parts of the web app/); await rest(300); await pic(`11-licences-${n}`); await press('Parts of this app'); await sees('its text', /Text of app/); git.now.answer = 404;
    }
    const u = java.updates; delete java.updates; await p.goto('about:blank'); await p.goto('file://' + path.resolve(UI) + '/ui/index.html'); await press('Phone options'); await sees('from a store: the page', /About/i); is('has nothing about updates', !/update/i.test(await text())); java.updates = u;
} catch (e) { is('the test runs to its end', false, e.stack); } finally { await b.close(); await stop(); git.close(); fs.rmSync(W, { recursive: true, force: true }); }
console.log(bad ? `${bad} FAILED` : 'all passed'); process.exit(bad ? 1 : 0);
