// The releases on GitHub, for ReleaseTest.java. usage: serve.mjs <port> <file for the user agents>
import http from 'node:http'; import fs from 'node:fs'; import { randomBytes } from 'node:crypto'; import { updates } from '../fake-updates.mjs';
const port = +process.argv[2], at = `http://127.0.0.1:${port}/`, apk = randomBytes(3_000_000), more = f => { const u = updates('9.1.0', { apk, base: at + 'ours/' }); u.notes = at + 'ours/tag/v9.1.0'; f?.(u.files['server-android-arm64']); return u; };
http.createServer((q, r) => {
    fs.appendFileSync(process.argv[3], `${q.headers['user-agent']}|${Object.keys(q.headers).sort()}\n`);
    const json = o => r.end(typeof o === 'string' ? o : JSON.stringify(o)), go = to => { r.writeHead(302, { Location: to }); r.end(); }, w = q.url.split('/').pop();
    if (q.url.startsWith('/file/')) switch (w) {
        case 'good': return json(more()); case 'sent-on': return go(at + 'file/good'); case 'sent-away': return go(`http://localhost:${port}/file/good`); case 'in-circles': return go(at + 'file/in-circles');
        case 'other-host': return json(more(f => { f.url = 'https://example.org/a.apk'; })); case 'bad-hash-text': return json(more(f => { f.sha256 = 'abc'; })); case 'no-code': return json(more(f => { delete f.versionCode; }));
        case 'garbage': return json('<html>'); case 'too-large': return json({ ...more(), x: 'x'.repeat(200000) }); case 'busy': r.writeHead(503); return r.end(); case 'cut': r.writeHead(200, { 'Content-Length': 5000 }); r.write('{'); return setTimeout(() => r.destroy(), 50);
        default: r.writeHead(404); return r.end();
    }
    switch (w) {
        case 'server-arm64.apk': return go(at + 'ours/store/the-file'); case 'the-file': return r.end(apk);
        case 'changed': { const b = Buffer.from(apk); b[1000] ^= 1; return r.end(b); } case 'longer': return r.end(Buffer.concat([apk, apk])); case 'shorter': return r.end(apk.subarray(0, 1000));
        case 'broken': r.writeHead(200, { 'Content-Length': apk.length }); r.write(apk.subarray(0, 500000)); return setTimeout(() => r.destroy(), 50);
        case 'elsewhere': return go('http://localhost:' + port + '/ours/the-file'); default: r.writeHead(404); return r.end();
    }
}).listen(port, '127.0.0.1');
