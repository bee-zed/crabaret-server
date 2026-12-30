// A stand-in for the phone app's Java side and its media server, so that the app's own screens (android/app/src/main/assets/ui) run in a browser.
// Everything it says is fixed, the clock too: the same screen gives the same picture.
import fs from 'node:fs'; import path from 'node:path';
const NOW = Date.UTC(2026, 11, 26, 9, 0), LONG = 'The Extraordinarily Long Name of a Film That Nobody Remembers, Part Two: Donaudampfschifffahrtsgesellschaft';
const people = [['1', 'viewer', 'viewer', true], ['2', 'Sam', 'sam', false], ['3', 'A person with quite a long display name for a small screen', 'averyveryverylongusernamewithoutspaces01', false]];
/** The states a screen can be in. Each changes the usual one, a running server. */
export const STATES = {
    running() {},
    stopped(p) { p.module.state = 'stopped'; p.module.wanted = false; },
    starting(p) { p.module.state = 'starting'; },
    failed(p) { p.module.state = 'failed'; p.module.problem = 'Another app on this phone already uses port 16192'; },
    held(p) { p.module.state = 'stopped'; p.held = 'The battery is at 7%. The server goes on when it is charging or above 15%'; },
    fresh(p) { p.may = { files: false, battery: false, notifications: false, launch: false }; Object.assign(p.status, { administrator: false, users: 0, movies: 0, episodes: 0, libraries: [] }); p.module.settings.libraries = []; p.converting = null; },
    // Everything at once, with long names
    full(p) {
        p.may = { files: true, battery: false, notifications: false, launch: false }; p.device.address = 'a-phone-with-a-long-name.home.example.org'; p.module.port = 65535;
        p.updates = { ...p.updates, newest: '0.4.0', notes: 'https://example.org/notes', size: 48e6 }; p.converting = { name: LONG, percent: 37, why: '' };
        Object.assign(p.status, { waiting: 2, movies: 12043, episodes: 30125, videos: 4210, musicVideos: 1, memoryBytes: 1.25e9, playing: [{ title: LONG, user: 'averyveryverylongusernamewithoutspaces01', device: 'Television in the living room', paused: true }] });
        p.waiting = people.slice(1).map(([id, name, username]) => ({ id: 'w' + id, name, username, email: `${username}@example.org`, since: NOW - 7.2e6 }));
    },
    loading(p) { p.updates = { ...p.updates, newest: '0.4.0', notes: 'https://example.org/notes', size: 48e6, state: 'loading', percent: 40 }; },
    ready(p) { p.updates = { ...p.updates, newest: '0.4.0', notes: 'https://example.org/notes', size: 48e6, state: 'ready', problem: 'The last try did not finish.' }; }
};
function phone(about, theme, state) {
    const p = {
        module: { about, settings: { serverName: 'Living room', port: 16192, libraries: [{ name: 'Films', kind: 'movies', path: '/films' }], prepare: true, prepareGb: 10, checkUpdates: true }, state: 'running', problem: '', port: 16192, wanted: true, since: NOW - 9e6 },
        device: { name: 'Phone', address: '192.0.2.24', battery: 82, charging: true, celsius: 29.5, freeBytes: 41e9 }, may: { files: true, battery: true, notifications: true }, held: '',
        updates: { here: '0.3.1', at: NOW - 3.6e6, newest: '', state: 'idle', percent: 0, problem: '', mayInstall: true }, converting: { name: 'Big Buck Bunny', percent: 37, why: '' }, waiting: [],
        status: { movies: 12, episodes: 24, memoryBytes: 21e6, users: 3, administrator: true, waiting: 0, playing: [], scan: { running: false, problems: [] }, libraries: [{ id: 'a', name: 'Films' }, { id: 'b', name: 'Series for the children' }], signUp: { open: true, approval: false, allFolders: false, folders: ['a'] } }
    };
    STATES[state](p);
    const wave = (n, k) => Math.round(Math.abs(Math.sin(n / k)) * 100);
    const server = {
        status: p.status, waiting: p.waiting, convert: { ready: 3, waiting: 5 },
        users: people.slice(0, p.status.users).map(([id, name, username, admin]) => ({ id, name, username, admin, allFolders: id === '2', folders: ['a', 'b'] })),
        metrics: { minutes: Array.from({ length: 60 }, (_, n) => ({ at: NOW - (59 - n) * 6e4, bytes: wave(n, 9) * 2e5, cpuMs: wave(n, 5) * 90 })), upSeconds: 9000, cores: 8, memoryBytes: 21e6, plays: [1, 1, 2, 4, 4, 4, 6].map(d => NOW - d * 8.64e7), storage: [{ name: 'Films', bytes: 64e9 }, { name: 'Series for the children', bytes: 21e9 }] },
        activity: Array.from({ length: 20 }, (_, n) => ({ at: NOW - n * 9e5, severity: n === 3 ? 'Error' : 'Information', text: n === 3 ? 'Sign-in failed for sam' : n % 2 ? 'viewer is playing Big Buck Bunny on Television' : 'viewer signed in' }))
    };
    return (what, a) => {
        switch (what) {
            case 'state': return { modules: [p.module], device: p.device, settings: { startAtBoot: true, onlyCharging: false, keepAwake: true, protect: true, heatLimit: 45 }, theme, may: p.may, held: p.held, heldForHeat: false, updates: p.updates, converting: p.converting, version: 'Crabaret Server 0.3.1' };
            case 'history': return Array.from({ length: 200 }, (_, n) => ({ at: NOW - (199 - n) * 3e5, level: Math.round(90 - n * 0.2), celsius: Math.round(300 + 60 * Math.sin(n / 25)) / 10, charging: false }));
            case 'log': return Array.from({ length: 40 }, (_, n) => `2026-12-26T09:00:${10 + n} ${n % 5 ? 'ready on port 16192' : 'a longer line, about a file that could not be read: /storage/emulated/0/Films/a-long-folder-name/a-long-file-name.mkv'}`).join('\n');
            case 'licence': return 'GNU GENERAL PUBLIC LICENSE\n\n' + 'Everyone is permitted to copy and distribute verbatim copies of this licence document. '.repeat(60);
            case 'ask': return server[a.path.slice('/_module/'.length)] ?? null;
            default: return null;
        }
    };
}
/** The space that bars, a camera or the keyboard take at the edges */
export const edges = (p, e) => p.evaluate(e => { for (const k in e) document.documentElement.style.setProperty('--' + k, e[k] + 'px'); window.app?.edges?.(); }, e);
/** Opens the screens. insets as the phone gives them, in px; font as in Android's settings: 1.3 is large. page.asked lists what the page asked for. */
export async function visit(b, ui, { width, height, theme = 'dark', state = 'running', font = 1, insets = {} }) {
    const say = phone(JSON.parse(fs.readFileSync(path.join(ui, '../modules/media/module.json'))), theme, state), p = await b.newPage(); p.asked = []; p.errors = [];
    p.on('pageerror', e => p.errors.push(e.message)); await p.setViewport({ width, height, isMobile: true, hasTouch: true }); await p.emulateTimezone('UTC'); await p.emulateMediaFeatures([{ name: 'prefers-reduced-motion', value: 'reduce' }]);
    await p.exposeFunction('__phone', (what, a) => { p.asked.push([what, a]); return say(what, a); });
    await p.evaluateOnNewDocument(now => { const D = Date; window.Date = class extends D { constructor(...a) { super(...(a.length ? a : [now])); } static now() { return now; } }; window.Hub = { call: async (id, what, a) => app.answer(id, true, await window.__phone(what, JSON.parse(a))) }; }, NOW);
    await p.goto(`file://${path.resolve(ui)}/index.html#${theme}`);
    await edges(p, { top: 24, ...insets });
    // Android's font size makes words larger and leaves every other measure alone
    if (font !== 1) await p.evaluate(css => { const s = document.createElement('style'); s.textContent = css; document.querySelector('link').replaceWith(s); }, fs.readFileSync(ui + '/app.css', 'utf8').replace(/(font(?:-size)?:[^;}]*?)([\d.]+)px/g, (_, a, n) => `${a}${n * font}px`));
    await p.waitForFunction(() => document.querySelector('#page').childElementCount); await p.evaluate(() => document.fonts.ready); return p;
}
