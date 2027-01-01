// The administrator's side of the converter, against the finished server: who may ask, what is answered, testing it
// again, removing it, and that the program that converts cannot be chosen over the network. Nothing is downloaded: the
// server has real builds in its table, so no administrator asks here for one to be installed (only the refusals of
// others are asked for). Installing has tests of its own in server/src/install.rs, against a server on this
// computer. Needs ffmpeg on the PATH and a computer that the table has a build for; all on 127.0.0.1.
// usage: check-converter-admin.mjs <server program>
import { spawn, spawnSync } from 'node:child_process'; import { randomBytes } from 'node:crypto'; import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path';
const PROGRAM = path.resolve(process.argv[2]), port = 8134, U = `http://127.0.0.1:${port}`, rest = ms => new Promise(z => setTimeout(z, ms));
let bad = 0; const is = (n, ok, more = '') => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : JSON.stringify(more)?.slice(0, 600)); };

const D = fs.mkdtempSync(os.tmpdir() + '/converter-admin-'), PW = randomBytes(12).toString('hex'), ADDED = D + '/addons/ffmpeg';
fs.writeFileSync(D + '/config.json', JSON.stringify({ port, address: '127.0.0.1', discovery: false, checkUpdates: false, libraries: [] }));
// The first one added is the administrator
for (const name of ['boss', 'kim']) { const r = spawnSync(PROGRAM, ['--data', D, '--add-user', name], { input: PW + '\n' }); if (r.status !== 0) throw new Error(String(r.stderr ?? r.error)); }

let server, said = '';
async function start(env = {}) {
    said = ''; server = spawn(PROGRAM, ['--data', D], { env: { ...process.env, TMDB_API: 'http://127.0.0.1:9', ...env }, stdio: ['ignore', 'pipe', 'pipe'] });
    server.stdout.on('data', d => said += d); server.stderr.on('data', d => said += d);
    for (let i = 0; i < 100; i++) { try { if ((await fetch(U + '/health')).ok) return; } catch { /* not yet */ } await rest(100); }
    throw new Error('the server does not start: ' + said);
}
async function stop() { const s = server; server = null; if (s && s.exitCode === null) { const end = new Promise(z => s.on('exit', z)); s.kill(); await end; } }

const CLIENT = 'MediaBrowser Client="t", Device="t", Version="1"';
async function ask(method, q, who, body) {
    const r = await fetch(U + q, { method, headers: { 'Content-Type': 'application/json', Authorization: who ? `${CLIENT}, DeviceId="${who.name}", Token="${who.token}"` : `${CLIENT}, DeviceId="nobody"` }, body: body && JSON.stringify(body) });
    const text = await r.text(); let json; try { json = JSON.parse(text); } catch { /* not JSON */ }
    return { s: r.status, text, j: json };
}
const signIn = async name => ({ name, token: (await (await fetch(U + '/Users/AuthenticateByName', { method: 'POST', headers: { 'Content-Type': 'application/json', Authorization: `${CLIENT}, DeviceId="${name}"` }, body: JSON.stringify({ Username: name, Pw: PW }) })).json()).AccessToken });

const C = '/Crabaret/Converter';
const ROUTES = [['GET', C], ['POST', C + '/Test'], ['POST', C + '/Install'], ['DELETE', C], ['DELETE', C + '/Speeds']];
const KEYS = 'About,Added,CanInstall,Configured,Done,DownloadBytes,InstalledBytes,Pictures,PicturesWhy,Source,Speeds,State,Version,Why';
let boss;
/** The status, once nothing is being done any more */
async function settled() { for (let i = 0; i < 200; i++) { const r = await ask('GET', C, boss); if (r.j?.State !== 'testing') return r.j; await rest(100); } throw new Error('it stays testing'); }
/** Puts something where an added FFmpeg would be: a script that leaves a mark if it is ever run */
const SCRIPT = '#!/bin/sh\ntouch "$0.ran"\n';
const plant = (version = '0.0', text = SCRIPT) => { fs.mkdirSync(`${ADDED}/${version}`, { recursive: true }); fs.writeFileSync(`${ADDED}/${version}/ffmpeg`, text, { mode: 0o700 }); };
const OTHER_VERSION = 'the added FFmpeg: it is from another version of this server; install it again';
const CHANGED = 'the added FFmpeg: it has been changed since it was installed, so it is not used; install it again';

try {
    await start();
    boss = await signIn('boss'); const kim = await signIn('kim');

    for (const [m, q] of ROUTES) {
        is(`${m} ${q}: not without a sign-in`, (await ask(m, q)).s === 401);
        is(`${m} ${q}: not for an ordinary user`, (await ask(m, q, kim)).s === 403);
    }

    let c = await settled();
    console.log('     system:', JSON.stringify(c));
    is('the shape of the answer', Object.keys(c).sort().join() === KEYS, c);
    is('the FFmpeg of this computer', c.State === 'ready' && c.Source === 'system' && /\d/.test(c.Version) && c.Why === null && c.Added === false && c.Configured === false, c);
    // The sizes and the version are the server's own, from its table
    const whole = n => Number.isInteger(n) && n > 0;
    const VERSION = /^https:\/\/github\.com\/bee-zed\/crabaret\/releases\/tag\/ffmpeg-([0-9A-Za-z.-]+)$/.exec(c.About)?.[1], SIZE = c.InstalledBytes;
    is('there is a build for this computer, with its sizes and where it comes from', c.CanInstall === true && whole(c.DownloadBytes) && whole(SIZE) && c.Done === 0 && VERSION !== undefined, c);
    const settings = async () => (await ask('GET', '/Crabaret/Settings', boss)).j;
    is('the settings say that films can be converted while watched', (await settings()).canConvertLive === true && (await settings()).canPrepare === false, await settings());
    await ask('POST', '/Crabaret/Settings', boss, { convertLive: false });
    is('also when the owner has that switched off', (await settings()).canConvertLive === true && (await settings()).values.convertLive === false, await settings());

    const test = await ask('POST', C + '/Test', boss);
    is('a test answers at once, with the status', test.s === 200 && Object.keys(test.j).sort().join() === KEYS, test.text);
    c = await settled();
    is('and finds it again', c.State === 'ready' && c.Source === 'system', c);

    const remove = await ask('DELETE', C, boss);
    is('the FFmpeg of the computer is not removed', remove.s === 400 && /not ours to remove/.test(remove.j?.error) && (await settled()).State === 'ready', remove.text);

    const before = fs.readFileSync(D + '/config.json', 'utf8');
    for (const body of [{ ffmpegPath: '/bin/true' }, { FfmpegPath: '/bin/true' }, { ffmpeg_path: '/bin/true' }]) {
        const r = await ask('POST', '/Crabaret/Settings', boss, body);
        is(`the program cannot be chosen over the network (${Object.keys(body)[0]})`, r.s >= 400 && fs.readFileSync(D + '/config.json', 'utf8') === before, r.text);
    }

    // Something in the add-on's folder that is not the build in the table
    for (const [what, version, text, why] of [
        ['one of another version', '0.0', SCRIPT, OTHER_VERSION],
        ['one of another size, where the build belongs', VERSION, SCRIPT, CHANGED],
        // Only the SHA-256 can tell this one from the build
        ['one of the right size and other content', VERSION, SCRIPT.padEnd(SIZE, '#'), CHANGED],
    ]) {
        plant(version, text);
        await ask('POST', C + '/Test', boss); c = await settled();
        console.log('     passed over:', JSON.stringify(c));
        is(`${what}: not run, and that is said`, c.State === 'ready' && c.Source === 'system' && c.Added === true && c.Why === why && !fs.existsSync(`${ADDED}/${version}/ffmpeg.ran`), c);
        const removed = await ask('DELETE', C, boss);
        is(`${what}: can be removed`, removed.s === 200 && removed.j.State === 'ready' && removed.j.Why === null && removed.j.Added === false && !fs.existsSync(ADDED), removed.text);
    }
    await stop();

    // One that config.json names comes before the added one, which is kept
    const own = process.env.PATH.split(path.delimiter).map(f => path.join(f, 'ffmpeg')).find(f => path.isAbsolute(f) && fs.existsSync(f));
    const config = fs.readFileSync(D + '/config.json', 'utf8');
    fs.writeFileSync(D + '/config.json', JSON.stringify({ ...JSON.parse(config), ffmpegPath: own }));
    plant(); await start();
    boss = await signIn('boss');
    c = await settled();
    is('the one named in config.json, with the added one kept', c.State === 'ready' && c.Source === 'system' && c.Configured === true && c.Added === true && c.Why === null, c);
    is('the added one can be removed', (await ask('DELETE', C, boss)).j?.Added === false && !fs.existsSync(ADDED));
    await stop();
    fs.writeFileSync(D + '/config.json', config);

    // A computer without FFmpeg, and what an earlier run left unfinished
    fs.mkdirSync(D + '/empty'); fs.mkdirSync(ADDED, { recursive: true }); fs.writeFileSync(ADDED + '/download-dead.part', 'x');
    await start({ PATH: D + '/empty' });
    boss = await signIn('boss');
    c = await settled();
    console.log('     absent:', JSON.stringify(c));
    is('no FFmpeg: absent', c.State === 'absent' && c.Source === null && c.Version === null && c.Why === null, c);
    is('what was left unfinished is gone', !fs.existsSync(ADDED + '/download-dead.part'), fs.readdirSync(ADDED));
    is('and films cannot be converted', (await settings()).canConvertLive === false);
    const nothing = await ask('DELETE', C, boss);
    is('nothing to remove', nothing.s === 400 && /nothing to remove/.test(nothing.j?.error), nothing.text);
    plant();
    await ask('POST', C + '/Test', boss); c = await settled();
    console.log('     failed:', JSON.stringify(c));
    is('only something that cannot be run: failed, with the reason', c.State === 'failed' && c.Added === true && c.Why === OTHER_VERSION, c);
    is('removed: absent again', (await ask('DELETE', C, boss)).j?.State === 'absent');
} catch (e) { is('the test runs to its end', false, e.stack); } finally { await stop(); fs.rmSync(D, { recursive: true, force: true }); }
console.log(bad ? bad + ' FAILED' : 'all passed'); process.exit(bad ? 1 : 0);
