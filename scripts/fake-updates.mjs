// Stands in for the project's releases on GitHub, for check-update.mjs and check-installer.sh. The path says how it answers.
import http from 'node:http'; import { createHash } from 'node:crypto';
const OURS = 'https://github.com/bee-zed/crabaret/releases/';
/** An update file as the releases have it. `base`: where the downloads are. */
export const updates = (version, { apk = Buffer.from('not an app'), code = 99, base = OURS, more = {} } = {}) => {
    const f = (name, x = {}) => ({ name, url: `${base}download/v${version}/${name}`, size: apk.length, sha256: createHash('sha256').update(apk).digest('hex'), ...x });
    return { version, notes: `${OURS}tag/v${version}`, files: { 'client-android': f('crabaret.apk', { versionCode: code }), 'server-android-arm64': f('server-arm64.apk', { versionCode: code, ...more }), 'server-android-arm32': f('server-arm32.apk', { versionCode: code, ...more }), 'server-windows-setup': f('setup.exe'), 'server-linux-deb-x86_64': f('server.deb') } };
};
/** asked: every request, with its headers */
export function serve(port, here, now = {}) {
    const asked = [];
    const s = http.createServer((q, r) => {
        const what = q.url.split('?')[0].slice(1), json = o => { r.writeHead(200, { 'Content-Type': 'application/json' }); r.end(typeof o === 'string' ? o : JSON.stringify(o)); }, go = to => { r.writeHead(302, { Location: to }); r.end(); };
        asked.push({ method: q.method, url: q.url, headers: q.headers });
        const wrong = f => { const u = updates('9.0.0'); f(u); return u; };
        switch (now.answer ?? what) {
            case 'newer': return json(updates('9.1.0'));
            case 'same': return json(updates(here));
            case 'older': return json(updates('0.1.0'));
            case 'sent-on': return go(`http://127.0.0.1:${port}/newer`);
            case 'sent-away': return go('http://localhost:' + port + '/newer');
            case 'in-circles': return go(`http://127.0.0.1:${port}/in-circles`);
            case 'other-host': return json(wrong(u => { u.files['server-linux-deb-x86_64'].url = 'https://example.org/server.deb'; }));
            case 'other-notes': return json(wrong(u => { u.notes = 'https://example.org/'; }));
            case 'garbage': return json('<html>Unicorn!</html>');
            case 'too-large': return json({ ...updates('9.1.0'), more: 'x'.repeat(200000) });
            case 'busy': r.writeHead(503); return r.end();
            case 'cut': r.writeHead(200, { 'Content-Length': 5000 }); r.write('{"version"'); return setTimeout(() => r.destroy(), 100);
            case 'slow': return setTimeout(() => json(updates('9.1.0')), 60000).unref();
            default: r.writeHead(404); return r.end('Not Found');
        }
    });
    return new Promise(z => s.listen(port, '127.0.0.1', () => z({ asked, now, close: () => { s.closeAllConnections(); s.close(); } })));
}
