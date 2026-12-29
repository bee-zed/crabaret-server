// The pictures people give themselves, seen from outside: who may send and remove them, what is
// taken for a picture, and that they survive a restart and go with their owner.
// usage: check-portraits.mjs <server program>     Everything stays on 127.0.0.1.
import { spawn, spawnSync } from 'node:child_process'; import { randomBytes } from 'node:crypto'; import fs from 'node:fs'; import os from 'node:os';
process.env.UPDATE_FILE ??= 'http://127.0.0.1:9/'; // tests ask GitHub nothing
const [, , PROGRAM] = process.argv, port = 8085, U = `http://127.0.0.1:${port}`, rest = ms => new Promise(z => setTimeout(z, ms));
let bad = 0; const is = (n, a, b) => { const ok = JSON.stringify(a) === JSON.stringify(b); if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : `got ${JSON.stringify(a)?.slice(0, 400)} wanted ${JSON.stringify(b)}`); };

const D = fs.mkdtempSync(os.tmpdir() + '/portraits-'), PW = randomBytes(12).toString('hex');
fs.writeFileSync(D + '/config.json', JSON.stringify({ port, address: '127.0.0.1', discovery: false, libraries: [] }));
// The first one added is the administrator
for (const name of ['ana', 'bo', 'cy']) { const r = spawnSync(PROGRAM, ['--data', D, '--add-user', name], { input: PW + '\n' }); if (r.status !== 0) throw new Error(String(r.stderr ?? r.error)); }

let server;
async function start() { server = spawn(PROGRAM, ['--data', D], { env: { ...process.env, TMDB_API: 'http://127.0.0.1:9' }, stdio: 'ignore' }); for (let i = 0; i < 50; i++) { try { if ((await fetch(U + '/health')).ok) return; } catch { /* not yet */ } await rest(100); } throw new Error('the server does not start'); }
async function stop() { const s = server; server = null; if (s) { const end = new Promise(z => s.on('exit', z)); s.kill(); await end; } }

const CLIENT = 'MediaBrowser Client="t", Device="t", Version="1"';
const as = who => ({ Authorization: who ? `${CLIENT}, DeviceId="${who.name}", Token="${who.token}"` : `${CLIENT}, DeviceId="nobody"` });
async function signIn(name) { const r = await fetch(U + '/Users/AuthenticateByName', { method: 'POST', headers: { ...as(), Authorization: `${CLIENT}, DeviceId="${name}"`, 'Content-Type': 'application/json' }, body: JSON.stringify({ Username: name, Pw: PW }) }); const j = await r.json(); return { name, token: j.AccessToken, id: j.User.Id, user: j.User }; }
/** Sends a picture as the web app does: base64 text with the picture's type */
const send = async (who, path, bytes, type = 'image/png') => (await fetch(U + path, { method: 'POST', headers: { ...as(who), 'Content-Type': type }, body: Buffer.from(bytes).toString('base64') })).status;
async function get(path, who, method = 'GET', more = {}) { const r = await fetch(U + path, { method, headers: { ...as(who), ...more } }); return { s: r.status, type: r.headers.get('content-type'), etag: r.headers.get('etag'), body: Buffer.from(await r.arrayBuffer()) }; }
const remove = async (who, path) => (await fetch(U + path, { method: 'DELETE', headers: as(who) })).status;
const tag = async (who, id) => JSON.parse((await get('/Users/' + id, who)).body).PrimaryImageTag;

// Two pictures of one dot each
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==', 'base64');
const GIF = Buffer.from('R0lGODlhAQABAIAAAP///wAAACwAAAAAAQABAAACAkQBADs=', 'base64');

try {
  await start();
  let ana = await signIn('ana'), bo = await signIn('bo'), cy = await signIn('cy');
  const mine = `/UserImage?userId=${bo.id}`, old = `/Users/${bo.id}/Images/Primary`;
  is('no picture: no tag', 'PrimaryImageTag' in bo.user, false);
  is('no picture: not found', (await get(mine)).s, 404);

  is('somebody sends their own', await send(bo, mine, PNG), 204);
  const a = await get(mine);
  is('it comes back, without a sign-in', [a.s, a.type, a.body.equals(PNG)], [200, 'image/png', true]);
  is('and at the older address', (await get(old)).body.equals(PNG), true);
  is('and with a number behind it', (await get(old + '/0')).body.equals(PNG), true);
  is('their own when no user is named', (await get('/UserImage', bo)).body.equals(PNG), true);
  is('nobody named and nobody signed in', (await get('/UserImage')).s, 400);
  const h = await get(mine, null, 'HEAD');
  is('HEAD', [h.s, h.type, h.body.length], [200, 'image/png', 0]);
  is('not sent again to who has it', (await get(mine, null, 'GET', { 'If-None-Match': a.etag })).s, 304);
  const first = await tag(bo, bo.id);
  is('a tag appears', typeof first, 'string');
  is('Me has it', JSON.parse((await get('/Users/Me', bo)).body).PrimaryImageTag, first);
  is('the list of users has it', JSON.parse((await get('/Users', ana)).body).find(u => u.Id === bo.id).PrimaryImageTag, first);
  is('the list of sessions has it', JSON.parse((await get('/Sessions', ana)).body).find(s => s.UserId === bo.id).UserPrimaryImageTag, first);
  is('the sign-in answer has it', (await signIn('bo')).user.PrimaryImageTag, first);
  bo = await signIn('bo');

  is('a second one, without userId', await send(bo, '/UserImage', GIF, 'image/gif'), 204);
  const b = await get(mine + '&tag=x');
  is('replaces the first', [b.type, b.body.equals(GIF)], ['image/gif', true]);
  const second = await tag(bo, bo.id);
  is('with a new tag', typeof second === 'string' && second !== first, true);

  is('nobody signed in', await send(null, mine, PNG), 401);
  is('somebody else may not send one', await send(cy, mine, PNG), 403);
  is('nor at the older address', await send(cy, old, PNG), 403);
  is('nor remove it', await remove(cy, mine), 403);
  is('nor at the older address', await remove(cy, old), 403);
  is('it is still there', (await get(mine)).body.equals(GIF), true);
  is('an administrator may', await send(ana, mine, PNG), 204);
  is('at the older address too', await send(bo, old + '/0', PNG), 204);

  is('a text is not a picture', await send(bo, mine, 'hello, I am text'), 400);
  is('nor is a picture of an unknown kind', await send(bo, mine, '<svg/>', 'image/svg+xml'), 400);
  is('a picture that is not declared as one', await send(bo, mine, PNG, 'text/plain'), 400);
  is('a little too large', await send(bo, mine, Buffer.concat([PNG, Buffer.alloc(5 << 20)])), 413);
  // Far too large: the server may close the connection before everything is sent
  is('far too large', await send(bo, mine, Buffer.concat([PNG, Buffer.alloc(30 << 20)])).catch(() => 413), 413);
  is('just small enough', await send(cy, '/UserImage', Buffer.concat([PNG, Buffer.alloc((5 << 20) - PNG.length)])), 204);
  is('nothing refused has changed it', (await get(mine)).body.equals(PNG), true);

  const kept = await tag(bo, bo.id);
  await stop(); await start();
  is('there after a restart', [(await get(mine)).body.equals(PNG), await tag(bo, bo.id)], [true, kept]);

  is('removed at the older address', [await remove(bo, old), (await get(mine)).s, await tag(bo, bo.id)], [204, 404, undefined]);
  is('removing again is no mistake', await remove(bo, mine), 204);
  await send(bo, mine, PNG);
  is('removed by an administrator', [await remove(ana, mine), (await get(mine)).s], [204, 404]);

  await send(bo, mine, PNG);
  is('the file is in the data folder', fs.readdirSync(`${D}/people/${bo.id}`).length, 1);
  is('a deleted user', (await remove(ana, '/Users/' + bo.id)), 204);
  is('takes the picture along', [fs.existsSync(`${D}/people/${bo.id}`), (await get(mine)).s], [false, 404]);
} finally {
  await stop();
  fs.rmSync(D, { recursive: true, force: true });
}
console.log(bad ? `${bad} FAILED` : 'all passed'); process.exit(bad ? 1 : 0);
