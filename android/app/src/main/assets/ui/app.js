'use strict';
// The screens of the phone app. Everything about a module (its name, settings, extras) comes from its module.json.
const $ = id => document.getElementById(id);
const ICONS = {
    back: 'M20 11H7.8l5.6-5.6L12 4l-8 8 8 8 1.4-1.4L7.8 13H20z', gear: 'M19.4 13a7.5 7.5 0 0 0 0-2l2-1.6-2-3.4-2.4 1a7.300 7.300 0 0 0-1.700-1L15 3.500h-4l-.4 2.500a7.300 7.300 0 0 0-1.700 1l-2.400-1-2 3.400 2 1.600a7.500 7.500 0 0 0 0 2l-2 1.600 2 3.400 2.400-1a7.300 7.300 0 0 0 1.700 1l.4 2.500h4l.4-2.500a7.300 7.300 0 0 0 1.700-1l2.400 1 2-3.400zM13 15.500a3.500 3.500 0 1 1 0-7 3.500 3.500 0 0 1 0 7z',
    go: 'M9 5l7 7-7 7-1.400-1.400L13.200 12 7.600 6.400z', copy: 'M16 2H4v14h2V4h10zM20 6H8v16h12zm-2 14h-8V8h8z', share: 'M18 16a3 3 0 0 0-2 .8l-7.100-4.100a3 3 0 0 0 0-1.400L15.900 7.200A3 3 0 1 0 15 5c0 .2 0 .5.100.700L8 9.800a3 3 0 1 0 0 4.400l7.100 4.200A3 3 0 1 0 18 16z',
    play: 'M8 5v14l11-7z', stop: 'M6 6h12v12H6z', folder: 'M10 4H2v16h20V6H12z', add: 'M19 13h-6v6h-2v-6H5v-2h6V5h2v6h6z', eye: 'M12 5C7 5 2.700 8.100 1 12c1.700 3.900 6 7 11 7s9.300-3.100 11-7c-1.700-3.900-6-7-11-7zm0 12a5 5 0 1 1 0-10 5 5 0 0 1 0 10zm0-8a3 3 0 1 0 0 6 3 3 0 0 0 0-6z', closed: 'M12 7a5 5 0 0 1 5 5c0 .600-.100 1.200-.300 1.800l2.900 2.900c1.500-1.300 2.700-2.900 3.400-4.700-1.700-4.400-6-7.500-11-7.500-1.400 0-2.700.300-4 .700l2.200 2.200C10.800 7.100 11.400 7 12 7zM2 4.300l2.300 2.300.500.400C3.100 8.300 1.800 10 1 12c1.700 4.400 6 7.500 11 7.500 1.600 0 3-.300 4.400-.800l.400.400 2.900 2.900 1.300-1.300L3.300 3 2 4.300zm5.500 5.500 1.600 1.600c0 .200-.100.400-.100.600a3 3 0 0 0 3 3c.200 0 .400 0 .700-.100l1.500 1.500c-.700.400-1.400.600-2.200.600a5 5 0 0 1-5-5c0-.800.200-1.500.500-2.200zm4.300-.800 3.200 3.200V12a3 3 0 0 0-3-3h-.200z', person: 'M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8zm0 2c-2.700 0-8 1.300-8 4v2h16v-2c0-2.700-5.300-4-8-4z',
    refresh: 'M17.700 6.300A8 8 0 1 0 19.700 14h-2.100A6 6 0 1 1 12 6c1.700 0 3.100.7 4.200 1.800L13 11h7V4z', log: 'M4 5h16v2H4zm0 4h16v2H4zm0 4h16v2H4zm0 4h10v2H4z', done: 'M9 16.200 4.800 12l-1.400 1.400L9 19 21 7l-1.400-1.400z', media: 'M4 4h16v16H4zm6 4.500v7l6-3.500z', bell: 'M12 22a2 2 0 0 0 2-2h-4a2 2 0 0 0 2 2zm6-6v-5c0-3.100-1.600-5.600-4.500-6.300V4a1.500 1.500 0 0 0-3 0v.7C7.600 5.400 6 7.900 6 11v5l-2 2v1h16v-1z', battery: 'M16 4h-2V2h-4v2H8a1 1 0 0 0-1 1v16a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V5a1 1 0 0 0-1-1zm-5 15v-5H9l4-7v5h2z', chart: 'M4 20h16v2H2V2h2zm3-9h3v7H7zm5-6h3v13h-3zm5 3h3v10h-3z', warn: 'M12 2 1 21h22zm-1 7h2v6h-2zm0 8h2v2h-2z', remove: 'M6 7h12l-1 14H7zm3-3h6l1 1h4v2H4V5h4z'
};
ICONS.home = 'M12 3 2 12h3v8h6v-6h2v6h6v-8h3z';
ICONS.update = 'M11 3h2v9.200l3.600-3.600L18 10l-6 6-6-6 1.400-1.400 3.600 3.600zM5 18h14v2H5z';
const icon = (n, c = '') => `<svg viewBox="0 0 24 24" class="${c}" aria-hidden="true"><path d="${ICONS[n] || ICONS.media}"/></svg>`;
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);

let S = null;            // what the app last reported
let metrics = {};        // module id -> what it has been doing, and its recent activity
let info = {};           // module id -> what the running server reports about itself
let users = {};          // module id -> its users
let newcomers = {};       // module id -> people who wait to be let in
let stack = [{ page: 'home' }];
let timer = null, visible = true, drawn = '';
const waiting = new Map(); let calls = 0;
const ask = (what, args = {}) => new Promise((ok, no) => { waiting.set(++calls, [ok, no]); window.Hub.call(calls, what, JSON.stringify(args)); });
const control = (m, method, path, body) => ask('ask', { module: m, method, path: '/_module/' + path, ...(body ? { body } : {}) });
const mod = id => S.modules.find(m => m.about.id === id);
const here = () => stack[stack.length - 1];
const wide = () => getComputedStyle($('rail')).display !== 'none'; // app.css decides

window.app = {
    answer(id, ok, v) { const w = waiting.get(id); waiting.delete(id); if (w) w[ok ? 0 : 1](ok ? v : new Error(v)); },
    shown(on) { visible = on; clearTimeout(timer); if (on) refresh(); },
    back() { if (!$('sheet').hidden) { close(); return true; } if (stack.length > 1) { stack.pop(); draw(true); return true; } return false; },
    /** The space at the edges has changed, most often for the keyboard: what is being typed stays in sight */
    edges() { if (performance.now() - turned < 1000) settle(); if (wide()) document.activeElement?.closest('#sheet input')?.scrollIntoView({ block: 'nearest' }); }
};
function toast(t) { $('toast').textContent = t; $('toast').classList.add('on'); clearTimeout(toast.t); toast.t = setTimeout(() => $('toast').classList.remove('on'), 3500); }
async function attempt(f, said) { try { const r = await f(); if (said) toast(said); return r ?? true; } catch (e) { toast(e.message); return null; } }

async function refresh() {
    clearTimeout(timer);
    try {
        S = await ask('state');
        await Promise.all(S.modules.filter(m => m.state === 'running').map(async m => {
            const id = m.about.id;
            try {
                info[id] = await control(id, 'GET', 'status');
                if (has(m, 'users') && (!users[id] || users[id].length !== info[id].users || here().page === 'people')) users[id] = await control(id, 'GET', 'users');
                if (info[id].waiting || newcomers[id]?.length) newcomers[id] = await control(id, 'GET', 'waiting');
                if (m.about.convert && m.settings[m.about.convert]) info[id].convert = await control(id, 'GET', 'convert');
                if (here().page === 'monitor') metrics[id] = { ...(has(m, 'metrics') ? await control(id, 'GET', 'metrics') : {}), activity: has(m, 'activity') ? await control(id, 'GET', 'activity') : [] };
            } catch { /* it may be stopping; the next look will tell */ }
        }));
        if (here().page === 'monitor') metrics.power = await ask('history');
        draw();
        // The press on "Download" was for this; if the app was left meanwhile, it goes on when it is seen again
        if (goOn && S.updates?.state !== 'loading') { goOn = false; if (S.updates?.state === 'ready') await ask('updateInstall'); }
    } catch (e) { toast(e.message); }
    const moving = S?.updates?.state === 'loading' || S?.modules.some(m => m.state === 'starting' || info[m.about.id]?.scan?.running || busy(info[m.about.id]?.details));
    if (visible) timer = setTimeout(refresh, moving ? 700 : 4000);
}
/** Versions are compared as numbers */
const later = (a, b) => { const x = a.split('.').map(Number), y = b.split('.').map(Number), n = x.findIndex((v, k) => v !== y[k]); return n >= 0 && x[n] > y[n]; };
let goOn = false;
/** The newest version that the app or a server has found, or null */
function newest() {
    const u = S.updates;
    if (!u) return null;
    let n = u.newest ? { version: u.newest, notes: u.notes, size: u.size } : null;
    for (const i of S.modules.map(m => info[m.about.id]?.update)) if (i?.IsNewer && (!n || later(i.Newest, n.version))) n = { version: i.Newest, notes: i.Notes, size: i.File?.size };
    return n;
}
function updates() {
    const u = S.updates, n = u && newest(), m = u && S.modules.find(m => m.about.settings.some(s => s.key === 'checkUpdates'));
    if (!u) return '';
    const at = Math.max(u.at, ...S.modules.map(m => info[m.about.id]?.update?.CheckedAt || 0)), row = (t, x, b = '') => `<div class="row">${icon('update')}<div style="flex:1"><b>${esc(t)}</b><span class="soft">${esc(x)}</span></div>${b}</div>`;
    const how = !n ? row(`Version ${u.here}`, at ? `No newer version was found. Looked ${ago(at)}${Date.now() - at >= 60000 ? ' ago' : ''}.` : 'Not looked for a newer version yet.')
        : u.state === 'loading' ? `<div class="row">${icon('update')}<div style="flex:1"><b>Downloading version ${esc(n.version)}</b><span class="soft">${u.percent}%</span><div class="progress" role="progressbar" aria-label="Downloading" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${u.percent}"><i style="width:${Math.max(1, u.percent)}%"></i></div></div><button class="button" data-act="updateCancel">Cancel</button></div>`
        : u.state === 'idle' ? line('updateLoad', 'update', 'Download and install', `Version ${n.version}${n.size ? `, ${size(n.size)}` : ''}. You have ${u.here}.`)
        : row(`Version ${n.version} is downloaded`, u.state === 'asking' ? 'Android asks whether to install it.' : 'Ready to install.', '<button class="button main" data-act="updateInstall">Install</button>');
    return `<h2>Updates</h2><div class="panel" data-module="${m?.about.id || ''}">${how}${n ? line('updateNotes', 'log', 'What is new', 'Opens the page on GitHub') : ''}${u.state === 'loading' ? '' : line('updateCheck', 'update', 'Check now', '', '', '')}${m ? toggle('checkUpdates', m.settings.checkUpdates, 'Look for updates once a day', 'Asks GitHub, which then sees your internet address. Nothing about you, your films or this server is sent.', 'change') : ''}</div>${u.problem ? `<p class="note bad" role="status">${esc(u.problem)}</p>` : ''}`;
}
const busy = d => d && !d.problem && d.done < d.total;
// Until the running server has said that there is nobody, nothing is offered for a first user
const nobody = i => !!i && !i.administrator;
/** The switch for a first user from another device is there only as long as there is none */
const firsts = m => m.state === 'running' && nobody(info[m.about.id]) ? m.about.settings.filter(s => s.people === 'first') : [];
const managed = m => has(m, 'users') && m.state === 'running' && info[m.about.id]?.administrator;
/** In words: which folders */
const seesWhat = (i, all, f) => all ? 'All folders' : i.libraries.filter(l => f.includes(l.id)).map(l => l.name).join(', ') || 'No folders';
/** Switches for choosing folders in a sheet; the single ones count only while "All folders" is off */
const picker = (i, all, f) => `<div class="picker ${all ? 'all' : ''}">${toggle('', all, 'All folders', 'Also those you add later.', 'tick')}${i.libraries.map(l => toggle(l.id, f.includes(l.id), l.name, '', 'tick')).join('')}</div>`;
const picked = () => { const v = [...$('sheet').querySelectorAll('.picker [role=switch]')].filter(b => b.getAttribute('aria-checked') === 'true').map(b => b.dataset.key); return { EnableAllFolders: v.includes(''), EnabledFolders: v.filter(Boolean) }; };
const has = (m, x) => (m.about.extras || []).includes(x);
function open(page, more) { stack.push({ page, ...more }); draw(true); window.scrollTo(0, 0); if (page === 'monitor') refresh(); }

// pieces
const WORDS = { running: 'Running', starting: 'Starting', stopped: 'Stopped', waiting: 'Trying again soon', failed: 'Cannot start', held: 'Waiting' };
const condition = m => (m.wanted && S.held ? 'held' : m.state);
const toggle = (key, on, title, help, act) => `<button type="button" class="row" role="switch" aria-checked="${!!on}" data-act="${act}" data-key="${esc(key)}"><div><b>${esc(title)}</b>${help ? `<span class="soft">${esc(help)}</span>` : ''}</div><span class="switch"></span></button>`;
const line = (act, ic, title, help, data = '', end = 'go') => `<button class="row" data-act="${act}" ${data}>${icon(ic)}<div><b>${esc(title)}</b>${help ? `<span class="soft">${esc(help)}</span>` : ''}</div>${end ? icon(end, 'go') : ''}</button>`;
const size = b => b > 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.round(b / 1e6)} MB`;
const url = m => S.device.address ? `http://${S.device.address}:${m.port}` : '';
function ago(ms) { const s = Math.max(0, (Date.now() - ms) / 1000); return s < 60 ? 'just now' : s < 3600 ? `${Math.floor(s / 60)} min` : s < 86400 ? `${Math.floor(s / 3600)} h` : `${Math.floor(s / 86400)} days`; }
const some = (n, one, many) => `${n} ${n === 1 ? one : many}`;

const data = b => b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : b >= 1e6 ? `${Math.round(b / 1e6)} MB` : b >= 1000 ? `${Math.round(b / 1000)} KB` : b ? 'under 1 KB' : '0 MB';
const percent = x => x > 0 && x < 0.001 ? 'under 0.1%' : `${(x * 100).toFixed(1)}%`;
const length = s => s < 3600 ? `${Math.floor(s / 60)} min` : s < 86400 ? `${Math.floor(s / 3600)} h` : `${Math.floor(s / 86400)} days`;
const clockTime = t => new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

// charts: one colour, one scale, the value under the finger written above, and the same numbers as a table
function frame(h, id, title, pts, say, when, plot, ends) {
    const pick = h.pick?.[id], x = pts[pick], top = pts.reduce((a, b) => b.v > a.v ? b : a, pts[0]);
    return `<section><h2>${title}</h2><div class="panel pad chart"><p class="soft read">${x ? `<b>${say(x.v)}</b> ${when(x.at)}` : top.v ? `Highest: <b>${say(top.v)}</b> ${when(top.at)}` : 'None yet'}</p>
    <div class="plot" data-chart="${id}" data-count="${pts.length}">${plot(pick)}</div><div class="ends">${ends.map(e => `<span>${e}</span>`).join('')}</div>
    <button class="soft table" data-act="table" data-key="${id}" aria-expanded="${!!h.table?.[id]}">${h.table?.[id] ? 'Hide the numbers' : 'Show the numbers'}</button>
    ${h.table?.[id] ? `<table>${pts.filter(p => p.v).slice(-60).reverse().map(p => `<tr><td>${when(p.at)}</td><td>${say(p.v)}</td></tr>`).join('') || '<tr><td>No numbers yet</td></tr>'}</table>` : ''}</div></section>`;
}
const bars = (h, id, title, pts, say, when, ends) => { const most = Math.max(1, ...pts.map(p => p.v)); return frame(h, id, title, pts, say, when, pick => pts.map((p, n) => `<i class="${pick === n ? 'on' : ''}" style="height:${p.v ? Math.max(3, p.v / most * 100) : 0}%"></i>`).join(''), ends); };
function curve(h, id, title, pts, say, low, high) {
    if (pts.length < 2) return `<section><h2>${title}</h2><div class="panel pad"><p class="soft">Measured every five minutes while a server is on. The curve appears after the second measurement.</p></div></section>`;
    const a = pts[0].at, z = pts[pts.length - 1].at, x = p => (p.at - a) / Math.max(1, z - a) * 100, lo = Math.min(low, ...pts.map(p => p.v)), hi = Math.max(high, ...pts.map(p => p.v)), y = p => 100 - (p.v - lo) / (hi - lo) * 100;
    // A long silence (the server was off, or the phone asleep) is a gap, not a line
    const d = pts.map((p, n) => `${n && p.at - pts[n - 1].at < 1.2e6 ? 'L' : 'M'}${x(p).toFixed(2)} ${y(p).toFixed(2)}`).join('');
    return frame(h, id, title, pts, say, clockTime, pick => `<svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true"><path d="${d}"/></svg>${pts[pick] ? `<u style="left:${x(pts[pick])}%"></u><em style="left:${x(pts[pick])}%;top:${y(pts[pick])}%"></em>` : ''}<s style="top:0">${say(hi)}</s><s style="bottom:0">${say(lo)}</s>`, [clockTime(a), clockTime(z)]);
}
function point(e) {
    const c = e.target.closest?.('[data-chart]');
    if (!c || (e.type === 'pointermove' && e.pointerType === 'touch' && !e.buttons)) return;
    const r = c.getBoundingClientRect(), n = Math.min(c.dataset.count - 1, Math.max(0, Math.floor((e.clientX - r.left) / r.width * c.dataset.count))), h = here();
    if (h.pick?.[c.dataset.chart] === n) return;
    h.pick = { [c.dataset.chart]: n };
    draw();
}
document.addEventListener('pointerdown', point);
document.addEventListener('pointermove', point);

/** What is still missing before this module is useful, most basic first */
function steps(m) {
    const l = [], folders = m.about.settings.find(s => s.type === 'folders'), i = info[m.about.id];
    if (folders && !S.may.files) l.push(line('allow', 'folder', 'Let the app read your files', 'Needed to find your films, series and videos.', 'data-key="files"'));
    if (has(m, 'users') && m.state === 'running' && nobody(i)) l.push(line('user', 'person', 'Create your user', 'You sign in with it from your other devices.'));
    if (folders && m.state === 'running' && i?.administrator && !m.settings[folders.key].length) l.push(line('shared', 'folder', 'Choose a folder', 'Where your films, series or videos are.', 'data-key="folders"'));
    if (managed(m) && i.waiting) l.push(line('go', 'person', `${some(i.waiting, 'person waits', 'people wait')} for you`, 'They want an account on this server.', `data-key="people" data-id="${m.about.id}"`));
    return l;
}
/** A count that is shown only where there is something to count */
const count = (n, one, more) => n ? `<div><b>${n}</b><span class="soft">${n === 1 ? one : more}</span></div>` : '';
function card(m) {
    const c = condition(m), a = url(m), i = c === 'running' ? info[m.about.id] : null, s = steps(m), on = m.wanted;
    return `<section class="panel pad server ${c}"><div class="status"><span class="dot"></span>${WORDS[c]}</div>
    ${m.problem || c === 'held' ? `<p class="note">${esc(c === 'held' ? S.held : m.problem)}.</p>`.replace('..<', '.<') : ''}
    ${c === 'held' && S.heldForHeat ? '<div class="buttons"><button class="button wide" data-act="heat">Change the limit</button></div>' : ''}
    ${c === 'running' ? (a ? `<div class="address"><span>${esc(a)}</span><button class="icon" aria-label="Copy the address" data-act="copy">${icon('copy')}</button><button class="icon" aria-label="Share the address" data-act="share">${icon('share')}</button></div><p class="soft">Open this address on any device on the same Wi-Fi.</p>` : '<p class="note">Not connected to Wi-Fi, so only this phone can reach it.</p>') : c === 'stopped' ? `<p class="soft" style="margin-top:6px">${esc(m.about.description)}.</p>` : ''}
    ${i ? `<div class="facts"><div><b>${i.movies}</b><span class="soft">${i.movies === 1 ? 'film' : 'films'}</span></div><div><b>${i.episodes}</b><span class="soft">${i.episodes === 1 ? 'episode' : 'episodes'}</span></div>${count(i.videos, 'video', 'videos')}${count(i.musicVideos, 'music video', 'music videos')}<div><b>${size(i.memoryBytes)}</b><span class="soft">memory</span></div></div>` : ''}
    <div class="buttons">${on ? `${c === 'running' ? `<button class="button main" data-act="open">${icon('play')}Open</button>` : ''}${c === 'failed' ? `<button class="button main" data-act="port">Change the port</button>` : ''}<button class="button ${c === 'running' || c === 'failed' ? '' : 'wide'}" data-act="stop">${icon('stop')}Stop</button>` : `<button class="button main wide" data-act="start">${icon('play')}Start</button>`}</div></section>
    ${s.length ? `<h2>${managed(m) && i?.waiting && s.length === 1 ? 'New accounts' : 'To finish setting up'}</h2><div class="panel">${s.join('')}</div>` : ''}
    ${i?.playing?.length ? `<h2>Playing now</h2><div class="panel">${i.playing.map(p => `<div class="row">${icon('play')}<div><b>${esc(p.series ? `${p.series}: ${p.title}` : p.title)}</b><span class="soft">${esc(p.user)} on ${esc(p.device)}${p.paused ? ', paused' : ''}</span></div></div>`).join('')}</div>` : ''}`;
}

/** Smaller versions of films that the phone makes while it charges: only how it is going. The choices are in Settings. */
function prepared(m) {
    const on = m.about.convert && m.state === 'running' && m.settings[m.about.convert], c = info[m.about.id]?.convert, n = S.converting;
    if (!on) return '';
    const done = c ? `${some(c.ready, 'film', 'films')} ready${c.waiting ? `, ${c.waiting} to do` : ''}.` : '';
    return `<h2>Preparing films</h2><div class="panel" data-module="${m.about.id}">${c?.full ? line('shared', 'warn', 'No space for the next film', done, 'data-key="convert"') : n && !n.why ? `<div class="row">${icon('media')}<div style="flex:1"><b>${esc(n.name)}</b><span class="soft">${n.percent}% done. ${done}</span><div class="progress" role="progressbar" aria-label="Preparing ${esc(n.name)}" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${n.percent}"><i style="width:${Math.max(1, n.percent)}%"></i></div></div></div>` : `<div class="row">${icon(n ? 'battery' : 'done')}<div><b>${esc(n ? n.why : c?.waiting ? 'Starting' : 'Nothing left to do')}</b><span class="soft">${done}</span></div></div>`}</div>`;
}

function heatLimit() {
    const now = S.settings.heatLimit;
    return `<section id="heat-limit"><h2>Heat limit</h2><div class="panel"><p class="soft" id="heat-help">${now ? `The server pauses when the battery reaches ${now}\u00a0°C, and goes on below ${now - 4}\u00a0°C.` : 'The server is never paused for heat.'}</p>
    <div class="choice heat" role="radiogroup" aria-label="Heat limit" aria-describedby="heat-help">${[0, 40, 45, 50, 55, 60].map(c => `<button type="button" role="radio" aria-checked="${now === c}" data-act="limit" data-key="${c}">${c ? `${c} °C` : '<span class="fit" aria-hidden="true">00 °C</span><span>Off</span>'}</button>`).join('')}</div>
    ${!now || now > 50 ? '<p class="note" role="status">Heat shortens the life of a battery, and a swollen battery is dangerous. Android still switches the phone off if it overheats.</p>' : ''}</div></section>`;
}

// Huawei and Honor only
const LAUNCH = 'In Settings, Battery, App launch: turn off automatic management for Crabaret Server and allow all three choices.';
const LICENCES = { 'gpl-3': ['GNU GPL, version 3', 'For this app as a whole'], 'gpl-2': ['GNU GPL, version 2', 'For the code of Crabaret, this or any later version'], app: ['Parts of this app', 'Libraries and the typeface, each with its licence'], web: ['Parts of the web app', 'Libraries, typefaces and symbols, each with its licence'] };
const PAGES = {
    home: {
        title: () => 'Crabaret Server', end: () => `<button class="icon narrow" aria-label="Settings" data-act="shared" data-key="all">${icon('gear')}</button>`,
        body() {
            const one = S.modules.length === 1, d = S.device, may = [], i = m => m.state === 'running' ? info[m.about.id] : null;
            if (!S.may.notifications) may.push(line('allow', 'bell', 'Allow notifications', 'Shows that a server is running, with a Stop button.', 'data-key="notifications"'));
            if (!S.may.battery) may.push(line('allow', 'battery', 'Let it run in the background', 'Otherwise the phone may stop it when the screen is off.', 'data-key="battery"'));
            if (S.may.launch === false) may.push(line('allow', 'battery', 'Stop the phone from closing servers', LAUNCH, 'data-key="launch"'));
            if (newest()) may.push(line('go', 'update', `Version ${newest().version} is available`, 'See what is new and install it.', 'data-key="phone"'));
            for (const m of S.modules) for (const s of m.about.settings) if (s.recommend && !m.settings[s.key]) if (m.state === 'running' && info[m.about.id]?.administrator) may.push(line('shared', 'media', s.recommend, 'Needs a free key.', `data-key="folders" data-id="${m.about.id}"`));
            return `<div class="cols home"><div>${S.modules.map(m => `<div data-module="${m.about.id}">${one ? '' : `<h2>${esc(m.about.name)}</h2>`}${card(m)}${i(m)?.scan?.problems?.length ? `<p class="note bad">Some folders could not be read: ${esc(i(m).scan.problems.join('; '))}</p>` : ''}${i(m)?.details?.problem ? `<p class="note bad">${esc(i(m).details.problem)}</p>` : ''}${one ? '' : prepared(m)}</div>`).join('')}</div>
            <div>${one ? prepared(S.modules[0]) : ''}${may.length ? `<h2>Recommended</h2><div class="panel">${may.join('')}</div>` : ''}
            <h2>This phone</h2><div class="panel pad"><div class="facts" style="margin:0"><div><b>${d.battery ?? '?'}%</b><span class="soft">${d.charging ? 'charging' : 'battery'}</span></div><div><b>${d.celsius ?? '?'} °C</b><span class="soft">battery heat</span></div><div><b>${size(d.freeBytes)}</b><span class="soft">free space</span></div></div></div>
            <div class="panel narrow" style="margin-top:12px">${line('go', 'chart', 'Monitor', 'Recent activity, data sent, processor and battery', 'data-key="monitor"')}${line('shared', 'gear', 'Settings', 'Folders, users and everything else, as in the web app', 'data-key="all"')}${line('go', 'battery', 'Phone options', 'Starting, charging, permissions, messages', 'data-key="phone"')}</div></div></div>`;
        }
    },
    log: { title: () => 'Messages', still: true, body: h => `<div class="panel"><pre>${esc(h.text ?? 'Loading')}</pre></div>`, load: async h => { h.text = await ask('log', { module: h.id }) || 'Nothing yet.'; } },
    monitor: {
        title: () => 'Monitor', body(h) {
            const l = S.modules.filter(m => m.state === 'running' && metrics[m.about.id]), now = Math.floor(Date.now() / 60000), p = metrics.power || [];
            let o = '';
            for (const m of l) {
                const x = metrics[m.about.id];
                if (l.length > 1) o += `<h2 class="all">${esc(m.about.name)}</h2>`;
                if (x.minutes) {
                    const by = new Map(x.minutes.map(y => [Math.round(y.at / 60000), y])), hour = Array.from({ length: 60 }, (_, n) => now - 59 + n), sum = k => x.minutes.reduce((a, y) => a + y[k], 0), span = Math.min(3600, Math.max(60, x.upSeconds));
                    const days = Array.from({ length: 7 }, (_, n) => { const d = new Date(); d.setHours(0, 0, 0, 0); d.setDate(d.getDate() - 6 + n); return d; }), same = (a, b) => new Date(a).toDateString() === b.toDateString();
                    o += `<div class="panel pad tiles all"><div><b>${data(sum('bytes'))}</b><span class="soft">sent in the last hour</span></div><div><b>${percent(sum('cpuMs') / (span * 1000 * x.cores))}</b><span class="soft">processor, last hour</span></div><div><b>${size(x.memoryBytes)}</b><span class="soft">memory</span></div><div><b>${length(x.upSeconds)}</b><span class="soft">running for</span></div></div>`;
                    o += bars(h, 'sent', 'Data sent each minute', hour.map(t => ({ at: t * 60000, v: by.get(t)?.bytes || 0 })), data, clockTime, ['1 hour ago', 'now']);
                    o += bars(h, 'plays', 'Films and episodes started', days.map(d => ({ at: +d, v: x.plays.filter(t => same(t, d)).length })), String, d => new Date(d).toLocaleDateString([], { weekday: 'long' }), days.map(d => d.toLocaleDateString([], { weekday: 'narrow' })));
                    const most = Math.max(1, ...x.storage.map(s => s.bytes));
                    o += `<section><h2>Space used by your folders</h2><div class="panel pad">${x.storage.map(s => `<div class="meter"><span>${esc(s.name)}</span><b>${data(s.bytes)}</b><i style="width:${Math.max(1, s.bytes / most * 100)}%"></i></div>`).join('') || '<p class="soft">No folders yet.</p>'}<p class="soft">${data(S.device.freeBytes)} free on this phone</p></div></section>`;
                }
                o += `<section class="${x.minutes && l.length === 1 ? 'long' : ''}"><h2>Recent activity</h2><div class="panel">${(x.activity || []).slice(0, h.all ? 50 : 8).map(a => `<div class="row">${icon(a.severity === 'Error' ? 'warn' : /playing/.test(a.text) ? 'play' : 'person', a.severity === 'Error' ? 'bad' : '')}<div><b>${esc(a.text)}</b><span class="soft">${ago(a.at)}${Date.now() - a.at >= 60000 ? ' ago' : ''}</span></div></div>`).join('') || '<div class="row"><div class="soft">Nothing yet.</div></div>'}${!h.all && x.activity?.length > 8 ? line('all', 'log', 'Show more', '', '', '') : ''}</div></section>`;
            }
            if (!l.length) o += '<p class="soft all" style="padding:12px 4px">Start a server to see what it does.</p>';
            return `<div class="cols charts">${o}${curve(h, 'level', 'Battery, last 24 hours', p.map(x => ({ at: x.at, v: x.level })), v => `${v}%`, 0, 100)}${curve(h, 'heat', 'Battery heat, last 24 hours', p.map(x => ({ at: x.at, v: x.celsius })), v => `${v} °C`, 20, 50)}</div>`;
        }
    },
    people: {
        title: () => 'Users', body(h) {
            const m = mod(h.id), i = m.state === 'running' && info[h.id], u = i && i.signUp;
            if (!u) return '<p class="soft" style="padding:12px 4px">Start the server to see its users.</p>';
            const w = newcomers[h.id] || [], full = p => `<b>${esc(p.name)}</b><span class="soft">${esc(p.username)}${p.email ? `, ${esc(p.email)}` : ''}</span>`;
            return `${w.length ? `<h2 style="margin-top:8px">Waiting (${w.length})</h2><div class="panel">${w.map(p => `<div class="row wait"><div>${full(p)}<span class="soft">Asked ${ago(p.since)}${Date.now() - p.since >= 60000 ? ' ago' : ''}</span></div><button class="button" data-act="refuse" data-key="${p.id}">Refuse</button><button class="button main" data-act="approve" data-key="${p.id}">Approve</button></div>`).join('')}</div>` : ''}
            <h2${w.length ? '' : ' style="margin-top:8px"'}>People</h2><div class="panel">${(users[h.id] || []).map(p => p.admin ? `<div class="row">${icon('person')}<div>${full(p)}<span class="soft">Administrator, sees all folders</span></div></div>` : `<button class="row" data-act="folders" data-key="${p.id}">${icon('person')}<div>${full(p)}<span class="soft">${esc(seesWhat(i, p.allFolders, p.folders))}</span></div>${icon('go', 'go')}</button>`).join('')}</div>
            <h2>Sign-up</h2><div class="panel">${toggle('openSignUp', u.open, 'Let people sign up', 'Anyone who can open the server can ask for an account. New people are never administrators.', 'option')}${u.open ? toggle('signUpApproval', u.approval, 'New accounts wait for an administrator', 'They cannot sign in until you approve them.', 'option') + (u.approval ? '' : line('newFolders', 'folder', 'Folders for new people', seesWhat(i, u.allFolders, u.folders))) : ''}</div>
            ${u.open && !u.approval && !u.allFolders && !u.folders.length ? '<p class="note">New people see nothing until you choose folders for them.</p>' : ''}`;
        }
    },
    phone: {
        title: () => 'Phone options', body: () => `<div class="cols"><div><h2 style="margin-top:8px">Appearance</h2><div class="panel"><div class="choice" style="padding:14px 16px" role="radiogroup" aria-label="Appearance">${[['dark', 'Dark'], ['light', 'Light'], ['system', 'Automatic']].map(([k, t]) => `<button type="button" role="radio" aria-checked="${S.theme === k}" data-act="theme" data-key="${k}">${t}</button>`).join('')}</div></div><h2>Running</h2><div class="panel">${toggle('startAtBoot', S.settings.startAtBoot, 'Start when the phone starts', 'Only what was running before. What you stopped stays stopped.', 'set')}${toggle('onlyCharging', S.settings.onlyCharging, 'Run only while charging', 'Stops when unplugged and starts again on the charger.', 'set')}${toggle('keepAwake', S.settings.keepAwake, 'Stay reachable with the screen off', 'Uses more battery. When this is off, other devices may not reach the phone while it sleeps, unless it is charging.', 'set')}${toggle('protect', S.settings.protect, 'Protect the battery', 'Pauses at 8% battery, and goes on when it is safe again.', 'set')}</div>${heatLimit()}
        <h2>Permissions</h2><div class="panel">${[['files', 'folder', 'Read files', 'Needed for your folders'], ['battery', 'battery', 'Run in the background', 'Keeps servers alive with the screen off'], ['notifications', 'bell', 'Notifications', 'Shows what is running']].map(([k, i, t, x]) => S.may[k] ? `<div class="row">${icon(i)}<div><b>${t}</b><span class="soft">Allowed</span></div></div>` : line('allow', i, t, `Not allowed yet. ${x}.`, `data-key="${k}"`)).join('')}${'launch' in S.may ? line('allow', 'battery', 'App launch', LAUNCH, 'data-key="launch"') : ''}</div></div>
        <div>${S.modules.filter(m => firsts(m).length || managed(m)).map(m => `<h2>Users</h2><div class="panel" data-module="${m.about.id}">${firsts(m).map(s => toggle(s.key, m.settings[s.key], s.label, s.help, 'change')).join('')}${managed(m) ? line('go', 'person', 'Users', `Folders, sign-up${info[m.about.id].waiting ? `. ${some(info[m.about.id].waiting, 'person waits', 'people wait')}` : ''}`, `data-key="people" data-id="${m.about.id}"`) : ''}</div>`).join('')}
        ${S.modules.map(m => `<h2>${esc(S.modules.length > 1 ? m.about.name : 'If something is wrong')}</h2><div class="panel" data-module="${m.about.id}">${line('go', 'log', 'Messages', 'What the server has reported', `data-key="log" data-id="${m.about.id}"`)}${line('port', 'gear', 'Port', `${m.settings.port}. Change it if another app uses it.`)}${has(m, 'users') && m.state === 'running' && users[m.about.id]?.length ? line('forgot', 'person', 'Forgotten password', 'Give somebody a new one') : ''}</div>`).join('')}
        ${updates()}
        <h2>About</h2><div class="panel pad"><p><b>${esc(S.version)}</b></p><p class="soft" style="margin-top:6px">Free software under the GNU General Public License: the code under version 2 or later, this app under version 3. The web app is a changed version of Jellyfin Web, and the media server speaks the Jellyfin API. This is a separate project, not made or endorsed by the Jellyfin team.</p><p class="soft" style="margin-top:10px">Posters and descriptions come from TMDB, if you add a key. This product uses the TMDB API but is not endorsed or certified by TMDB.</p></div><div class="panel" style="margin-top:12px">${line('go', 'log', 'Licences and source code', '', 'data-key="licences"')}</div></div></div>`
    },
    licences: {
        title: () => 'Licences', body: () => `<div class="panel">${Object.entries(LICENCES).map(([k, [t, x]]) => line('go', 'log', t, x, `data-key="licence" data-id="${k}"`)).join('')}</div><h2>Source code</h2><div class="panel">${line('source', 'share', 'Everything to build this app', 'github.com/bee-zed/crabaret')}</div>`
    },
    licence: { title: h => LICENCES[h.id][0], still: true, body: h => `<div class="panel"><pre>${esc(h.text ?? 'Loading')}</pre></div>`, load: async h => { h.text = await ask('licence', { name: h.id }) || 'Not in this build.'; } }
};
// The places of the rail, on windows wide enough for it. Every page without its own belongs to the phone's options.
const TABS = [['home', 'home', 'Home'], ['monitor', 'chart', 'Monitor'], ['all', 'gear', 'Settings'], ['phone', 'battery', 'Phone options']];
async function draw(entered) {
    if (!S) return;
    const h = here(), p = PAGES[h.page];
    if (entered && p.load) { h.list = null; await p.load(h); if (h !== here()) return; }
    if (!entered && p.still) return; // forms are not redrawn under the user's fingers
    if (!$('rail').innerHTML) $('rail').innerHTML = TABS.map(([k, i, t]) => `<button data-act="${k === 'all' ? 'shared' : 'tab'}" data-key="${k}">${icon(i)}<span>${t}</span></button>`).join('');
    const tab = TABS.some(t => t[0] === h.page) ? h.page : 'phone';
    for (const b of $('rail').children) if (b.dataset.key === tab) b.setAttribute('aria-current', 'page'); else b.removeAttribute('aria-current');
    const html = p.body(h), bar = (stack.length > 1 ? `<button class="icon ${TABS.some(t => t[0] === h.page) ? 'narrow' : ''}" aria-label="Back" data-act="back" style="margin-left:-10px">${icon('back')}</button>` : '') + `<h1>${esc(p.title(h))}</h1>` + (p.end?.() || '');
    if ($('bar').innerHTML !== bar) $('bar').innerHTML = bar;
    if (drawn !== html || entered) {
        const f = $('page').contains(document.activeElement) && document.activeElement.dataset, key = f?.act && `[data-act="${f.act}"]${f.key ? `[data-key="${CSS.escape(f.key)}"]` : ''}`;
        $('page').innerHTML = drawn = html;
        if (key && !entered) $('page').querySelector(key)?.focus({ preventScroll: true });
    }
    if (entered) { $('page').classList.remove('enter'); void $('page').offsetWidth; $('page').classList.add('enter'); }
}

// a form at the bottom of the screen
let submit = null;
function sheet(title, text, fields, button, done, danger) {
    $('sheet').innerHTML = `<form data-form="sheet" role="dialog" aria-modal="true" aria-label="${esc(title)}"><h1>${esc(title)}</h1>${text ? `<p class="soft">${esc(text)}</p>` : ''}${fields}<p class="bad" id="wrong" role="alert"></p><div class="buttons"><button type="button" class="button" data-act="close">Cancel</button><button class="button main ${danger ? 'danger' : ''}">${esc(button)}</button></div></form>`;
    $('toast').classList.remove('on'); // it would lie on the buttons
    $('sheet').hidden = false;
    submit = done;
    $('sheet').querySelector('input')?.focus();
}
function close() { $('sheet').hidden = true; $('sheet').innerHTML = ''; submit = null; }
const field = (name, label, type = 'text', more = '', needed = true) => `<label class="field"><b>${label}</b><span class="box ${type === 'password' ? 'secret' : ''}"><input name="${name}" type="${type}" aria-label="${label}" ${needed ? 'required' : ''} ${more}>${type === 'password' ? `<button type="button" class="eye" data-act="eye" aria-label="Show password">${icon('eye')}</button>` : ''}</span></label>`;
/** Shows or hides what is typed. Changing the type moves the cursor, so it is put back. */
function reveal(b, on) {
    const i = b.previousElementSibling, at = [i.selectionStart, i.selectionEnd];
    i.type = on ? 'text' : 'password';
    if (document.activeElement === i) i.setSelectionRange(...at);
    b.setAttribute('aria-label', on ? 'Hide password' : 'Show password');
    b.innerHTML = icon(on ? 'closed' : 'eye');
}

async function saveSettings(id, settings, said) {
    const m = mod(id), restart = await ask('save', { module: id, settings });
    if (m.wanted && m.state !== 'stopped') { if (restart || m.state !== 'running') await ask('restart', { module: id }); else await control(id, 'POST', 'reload'); }
    toast(said);
    await refresh();
}
const ACTS = {
    back: () => app.back(), close, go: (k, d) => open(k, { id: d.id }),
    tab: k => { stack = k === 'home' ? [] : [{ page: 'home' }]; open(k); },
    start: async (k, d, id) => { mod(id).wanted = true; mod(id).state = 'starting'; draw(); await ask('start', { module: id }); setTimeout(refresh, 300); },
    stop: async (k, d, id) => { delete info[id]; await ask('stop', { module: id }); mod(id).wanted = false; mod(id).state = 'stopped'; draw(); setTimeout(refresh, 800); },
    open: (k, d, id) => ask('open', { module: id }), copy: (k, d, id) => ask('copy', { text: url(mod(id)) }).then(() => toast('Address copied')), share: (k, d, id) => ask('share', { text: url(mod(id)) }),
    all: () => { here().all = true; draw(); }, table: k => { const h = here(); h.table = { ...h.table, [k]: !h.table?.[k] }; draw(); },
    allow: k => ask('allow', { what: k }),
    theme: k => ask('theme', { theme: k }),
    // The server looks at the heat again a moment after the answer
    limit: async k => { await ask('heatLimit', { celsius: Number(k) }); await refresh(); setTimeout(refresh, 500); },
    heat: () => { ACTS.tab('phone'); $('heat-limit').scrollIntoView(); },
    set: async (k, d, id, el) => { const on = el.getAttribute('aria-checked') !== 'true'; el.setAttribute('aria-checked', on); try { await ask('set', { key: k, on }); } catch (e) { el.setAttribute('aria-checked', !on); throw e; } await refresh(); },
    change: async (k, d, id, el) => { const on = el.getAttribute('aria-checked') !== 'true'; el.setAttribute('aria-checked', on); try { await saveSettings(id, { [k]: on }, on ? 'Turned on' : 'Turned off'); } catch (e) { el.setAttribute('aria-checked', !on); throw e; } },
    // Kept by the server, which knows the rules for them
    option: async (k, d, id, el) => { const on = el.getAttribute('aria-checked') !== 'true'; el.setAttribute('aria-checked', on); try { await control(id, 'POST', 'settings', { [k]: on }); toast(on ? 'Turned on' : 'Turned off'); } catch (e) { el.setAttribute('aria-checked', !on); throw e; } await refresh(); },
    tick: (k, d, id, el) => { const on = el.getAttribute('aria-checked') !== 'true'; el.setAttribute('aria-checked', on); if (!k) el.parentNode.classList.toggle('all', on); },
    newFolders: (k, d, id) => { const i = info[id]; sheet('Folders for new people', '', picker(i, i.signUp.allFolders, i.signUp.folders), 'Save', async () => { const p = picked(); await control(id, 'POST', 'settings', { signUpAllFolders: p.EnableAllFolders, signUpFolders: p.EnabledFolders }); toast('Saved'); await refresh(); }); },
    folders: (k, d, id) => { const u = users[id].find(u => u.id === k); sheet(`Folders for ${u.name}`, 'Counts at once, also for what is playing.', picker(info[id], u.allFolders, u.folders), 'Save', async () => { await control(id, 'POST', `users/${k}/folders`, picked()); toast('Saved'); await refresh(); }); },
    approve: (k, d, id) => { const u = newcomers[id].find(u => u.id === k); sheet(`Approve ${u.name}`, 'Choose what this person sees.', picker(info[id], false, []), 'Approve', async () => { await control(id, 'POST', `waiting/${k}`, picked()); toast(`${u.name} can sign in now`); await refresh(); }); },
    refuse: (k, d, id) => { const u = newcomers[id].find(u => u.id === k); sheet(`Refuse ${u.name}?`, 'The account is removed. The person can ask again while sign-up is on.', '', 'Refuse', async () => { await control(id, 'DELETE', `waiting/${k}`); toast('Refused'); await refresh(); }, true); },
    // The web app's own Settings, in a window of the app
    shared: async (k, d, id) => {
        const m = mod(d.id || id) || S.modules[0], i = info[m.about.id];
        if (m.state !== 'running') return toast('Start the server to change its settings');
        if (nobody(i)) return ACTS.user('', {}, m.about.id);
        if (k === 'folders' && !S.may.files) return ask('allow', { what: 'files' });
        await ask('settings', { module: m.about.id, path: m.about.settingsPages[k] });
    },
    updateCheck: async () => { try { await ask('updateCheck'); } finally { await refresh(); } if (!newest()) toast('This is the newest version'); },
    updateNotes: () => ask('updateNotes', { url: newest().notes }), source: () => ask('source'),
    updateCancel: async () => { goOn = false; await ask('updateCancel'); setTimeout(refresh, 300); },
    updateInstall: () => S.updates.mayInstall ? ask('updateInstall').then(refresh) : ACTS.updateMay(),
    updateMay: () => sheet('Let this app install updates', 'Android asks for this once. On the next screen, allow it for Crabaret Server. Then come back and press the button again.', '', 'Open settings', () => ask('allow', { what: 'install' })),
    updateLoad: () => {
        if (!S.updates.mayInstall) return ACTS.updateMay();
        const n = newest(), who = S.modules.flatMap(m => m.state === 'running' && info[m.about.id]?.playing || []), on = S.modules.some(m => m.wanted);
        sheet(`Install version ${n.version}?`, `${n.size ? `Downloads ${size(n.size)}. ` : ''}Then Android asks whether to install it.${on ? ' The server stops for a moment and starts again by itself.' : ''}`, who.length ? `<p class="bad" style="margin-top:12px">${who.map(p => `${esc(p.user)} is watching ${esc(p.series ? `${p.series}: ${p.title}` : p.title)}.`).join(' ')} This will be interrupted.</p>` : '', 'Download', async () => { await ask('updateLoad'); goOn = true; await refresh(); });
    },
    port: (k, d, id) => sheet('Change the port', 'The number at the end of the address, between 1024 and 65535. Your other devices then need the new address.', field('port', 'Port', 'text', `inputmode="numeric" value="${mod(id).settings.port}"`), 'Save', async f => { await saveSettings(id, { port: Number(f.port) }, 'Saved'); }),
    forgot: (k, d, id) => sheet('Forgotten password', 'Their devices have to sign in again.', `<div class="choice people" role="radiogroup" aria-label="User">${users[id].map((u, n) => `<button type="button" role="radio" aria-checked="${!n}" data-act="kind" data-key="${u.id}">${esc(u.name === u.username ? u.name : `${u.name} (${u.username})`)}</button>`).join('')}</div>` + field('password', 'New password', 'password', 'minlength="4" autocomplete="new-password"'), 'Change password', async f => { await control(id, 'POST', `users/${$('sheet').querySelector('[role=radio][aria-checked=true]').dataset.key}/password`, { password: f.password }); toast('Password changed'); }),
    kind: (k, d, id, el) => el.parentNode.querySelectorAll('button').forEach(b => b.setAttribute('aria-checked', b === el)),
    eye: (k, d, id, el) => reveal(el, el.previousElementSibling.type === 'password'),
    user(k, d, id) { sheet('Create your user', 'This one can change everything on the server.', field('username', 'Username, for signing in', 'text', 'maxlength="40" autocapitalize="none" autocomplete="off"') + field('name', 'Display name, seen by others (optional)', 'text', 'maxlength="60" autocomplete="off"', false) + field('email', 'Email (optional)', 'email', 'maxlength="254" autocomplete="off"', false) + field('password', 'Password', 'password', 'minlength="4" autocomplete="new-password"') + field('again', 'Repeat the password', 'password', 'minlength="4" autocomplete="new-password"'), 'Create', async f => { if (f.password !== f.again) throw new Error('The two passwords are not the same.'); await control(id, 'POST', 'users', { username: f.username, name: f.name || '', email: f.email || '', password: f.password }); delete users[id]; toast('User created'); await refresh(); }); }
};
document.addEventListener('click', e => {
    if (e.target.id === 'sheet') return close();
    const el = e.target.closest('[data-act]');
    if (!el) return;
    if (el.closest('form') && el.type !== 'submit') e.preventDefault();
    attempt(async () => { await ACTS[el.dataset.act](el.dataset.key, el.dataset, el.closest('[data-module]')?.dataset.module || here().id, el); });
});
// The field keeps the focus, and the phone its keyboard
document.addEventListener('mousedown', e => { if (e.target.closest('.eye')) e.preventDefault(); });
document.addEventListener('submit', async e => {
    e.preventDefault();
    e.target.querySelectorAll('.eye').forEach(b => reveal(b, false));
    const f = e.target, v = Object.fromEntries(new FormData(f)), b = f.querySelector('.main');
    b.disabled = true;
    try { await submit(v); close(); } catch (x) { $('wrong').textContent = x.message; b.disabled = false; }
});
// Turning the phone moves everything, and sideways the window is less than half as tall: what was in the middle of it comes
// back to the middle, also when it is turned back. The top would not do: what stands lower would be left below the window.
let spot = null, across = innerWidth, turned = 0;
const parts = () => [...$('page').querySelectorAll('h2, .row, .panel')];
/** The middle of the window that the bar leaves free */
const middle = () => ($('bar').offsetHeight + innerHeight) / 2;
document.addEventListener('scroll', () => {
    if (innerWidth !== across || performance.now() - turned < 500) return;
    const y = middle(), boxes = parts().map(e => e.getBoundingClientRect()), far = boxes.map(r => Math.abs((r.top + r.bottom) / 2 - y)), n = far.indexOf(Math.min(...far));
    // The part, and which point of it was in the middle, as a share of its height: a long text is one part, many windows tall
    spot = scrollY > 0 && n >= 0 ? [here(), n, (y - boxes[n].top) / boxes[n].height] : null;
}, { passive: true });
window.addEventListener('resize', () => {
    if (innerWidth === across) return;
    across = innerWidth; settle();
});
function settle() {
    turned = performance.now();
    const e = spot && spot[0] === here() && parts()[spot[1]];
    if (!e) return;
    const r = e.getBoundingClientRect();
    window.scrollBy(0, r.top + spot[2] * r.height - middle());
}
refresh().then(() => draw(true));
