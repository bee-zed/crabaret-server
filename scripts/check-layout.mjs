// The layout of the phone app's own screens on narrow, wide and low windows, and what must survive turning the phone. The phone and its server are played by fake-phone.mjs.
// usage: NODE_PATH=<folder with puppeteer-core> check-layout.mjs <picture folder>
import { createRequire } from 'node:module'; import fs from 'node:fs'; import path from 'node:path'; import { fileURLToPath } from 'node:url'; import { edges, visit } from './fake-phone.mjs';
const puppeteer = createRequire(process.env.NODE_PATH + '/')('puppeteer-core'), OUT = process.argv[2], UI = path.join(path.dirname(fileURLToPath(import.meta.url)), '../android/app/src/main/assets/ui'), rest = ms => new Promise(z => setTimeout(z, ms));
let bad = 0; const is = (n, ok, more = '') => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : JSON.stringify(more)?.slice(0, 500)); };
fs.mkdirSync(OUT, { recursive: true });
/** What is wrong on the screen, in words */
const faults = p => p.evaluate(() => {
    const o = [], name = e => (e.innerText || e.ariaLabel || e.name || '').trim().slice(0, 30), css = getComputedStyle(document.documentElement), edge = k => parseFloat(css.getPropertyValue(k)) || 0;
    if (document.documentElement.scrollWidth > innerWidth) o.push('scrolls sideways');
    for (const e of document.querySelectorAll('button, input, b, span, p, h1, h2, pre')) {
        const r = e.getBoundingClientRect(); if (!r.width) continue;
        if (r.left < edge('--left') - 1 || r.right > innerWidth - edge('--right') + 1) o.push('over the edge: ' + name(e));
        if (e.matches('button, input') && (r.width < 43.5 || r.height < 43.5)) o.push('too small to press: ' + name(e));
        if (innerWidth >= 600 && e.matches('.button') && r.width > 260) o.push('stretched: ' + name(e));
    }
    const rail = document.getElementById('rail'), f = document.querySelector('#sheet form')?.getBoundingClientRect();
    if (rail.offsetWidth && rail.scrollHeight > rail.clientHeight) o.push('the rail does not fit');
    if (!!rail.offsetWidth !== innerWidth >= 600) o.push('rail and width do not match');
    if (f && (f.top < 0 || f.bottom > innerHeight + 1)) o.push('the dialog leaves the window');
    if (rail.offsetWidth && !document.querySelector('#bar .icon:not(.narrow)') && Math.abs(document.querySelector('h1').getBoundingClientRect().left - document.querySelector('.panel').getBoundingClientRect().left) > 1) o.push('title and content do not line up');
    return [...new Set(o)];
});
const b = await puppeteer.launch({ executablePath: '/usr/bin/chromium-browser', headless: true, args: ['--no-sandbox', '--disable-gpu', '--hide-scrollbars', '--allow-file-access-from-files'] });
try {
    for (const [width, height] of [[360, 800], [599, 900], [600, 900], [800, 360], [840, 1100], [1280, 800]]) for (const o of [{}, { theme: 'light', state: 'full', font: 1.3 }, ...(width >= 600 ? [{ font: 2, insets: { left: 48, right: 24, bottom: 16 } }] : [])]) {
        const p = await visit(b, UI, { width, height, ...o }), n = `${width}x${height}${o.state ? ' everything at once, large letters' : o.font ? ' largest letters, camera at the side' : ''}`;
        for (const page of ['home', 'monitor', 'phone', 'people', 'licence']) {
            await p.evaluate(async page => { stack = [{ page: 'home' }]; if (page !== 'home') open(page, { id: page === 'licence' ? 'gpl-2' : 'media' }); else draw(true); await refresh(); }, page);
            const f = await faults(p); is(`${n}: ${page}`, !f.length, f); await p.screenshot({ path: `${OUT}/${n.replace(/[ ,]+/g, '-')}-${page}.png` });
        }
        await p.evaluate(() => ACTS.user('', {}, 'media')); const f = await faults(p); is(`${n}: dialog`, !f.length && !p.errors.length, [f, p.errors]); await p.close();
    }
    for (const [state, words] of [['running', 'Open,Stop'], ['full', 'Open,Stop'], ['stopped', 'Start'], ['starting', 'Stop'], ['failed', 'Change the port,Stop'], ['held', 'Stop']]) {
        const p = await visit(b, UI, { width: 800, height: 360, state }), l = await p.evaluate(() => [...document.querySelectorAll('.server .button')].filter(e => e.getBoundingClientRect().bottom <= innerHeight).map(e => e.innerText.trim()).join());
        is(`sideways, ${state}: the buttons show without scrolling`, l === words, l); await p.close();
    }

    const p = await visit(b, UI, { width: 800, height: 360, state: 'full' }), at = () => p.evaluate(() => `${here().page} ${document.querySelector('#rail [aria-current]').dataset.key} ${stack.length}`), press = k => p.click(`#rail [data-key="${k}"]`).then(() => rest(100));
    await press('monitor'); is('the rail opens a place', await at() === 'monitor monitor 2', await at());
    await press('phone'); is('places do not pile up', await at() === 'phone phone 2', await at());
    is('the pressed place keeps the focus', await p.evaluate(async () => { for (let i = 0; i < 3; i++) await refresh(); return document.activeElement.dataset.key === 'phone' && $('rail').contains(document.activeElement); }));
    await p.evaluate(() => { open('licences', {}); open('licence', { id: 'gpl-2' }); }); await rest(100); is('a page below keeps its place marked', await at() === 'licence phone 4', await at());
    await press('all'); is('Settings opens from a licence', p.asked.some(([w, a]) => w === 'settings' && a.path === '/mypreferencesmenu') && !p.errors.length, p.errors);
    is('back goes one page up', await p.evaluate(() => app.back()) && await at() === 'licences phone 3', await at());
    await press('home'); is('at home, back leaves the app', !await p.evaluate(() => app.back()));
    is('home keeps the focus in the rail', await p.evaluate(async () => { await refresh(); return $('rail').contains(document.activeElement); }));
    is('a slow page does not cover the next one', await p.evaluate(async () => { open('log', { id: 'media' }); ACTS.tab('home'); await new Promise(z => setTimeout(z, 300)); return !!document.querySelector('#page .server'); }));

    // Turning: page, place, dialog and words stay
    const turn = async (width, height, bars) => { await p.setViewport({ width, height, isMobile: true, hasTouch: true }); if (bars) { await rest(100); await edges(p, bars); } await rest(700); };
    await turn(360, 800); await p.evaluate(() => open('phone', {})); await rest(100);
    const middle = () => p.evaluate(() => { const y = ($('bar').offsetHeight + innerHeight) / 2; return [...document.querySelectorAll('#page .row')].map(e => [e.innerText.split('\n')[0], e.getBoundingClientRect()]).filter(([, r]) => r.top < y + 60 && r.bottom > y - 60).map(x => x[0]); }), where = () => p.evaluate(() => scrollY);
    // A row is put in the middle: the page has parts without rows, so a fixed place may show none
    await p.evaluate(() => { const r = [...document.querySelectorAll('#page .row')].find(e => e.getBoundingClientRect().top + scrollY > 900), b = r.getBoundingClientRect(); window.scrollTo(0, (b.top + b.bottom) / 2 + scrollY - ($('bar').offsetHeight + innerHeight) / 2); }); await rest(700); const was = await middle(), y = await where(); await turn(800, 360); const now = await middle();
    is('turned: the same place in the middle', now.includes(was[0]), [was, now]); await turn(360, 800); is('turned back: exactly there', Math.abs(await where() - y) < 2, [y, await where()]);
    await turn(800, 360, { left: 48, right: 24 }); const beside = await middle(); is('turned, and the bars at the side come later: still the same place', beside.includes(was[0]), [was, beside]);
    await turn(360, 800, { left: 0, right: 0 }); is('and back again', Math.abs(await where() - y) < 2, [y, await where()]);
    // What stands low on the upright screen is still there sideways, where the window is less than half as tall
    const updates = () => p.evaluate(() => { const r = [...document.querySelectorAll('#page h2')].find(e => e.innerText === 'Updates').getBoundingClientRect(); return [r.top - $('bar').offsetHeight, r.bottom, innerHeight]; });
    for (const share of [0.35, 0.5, 0.6]) {
        await p.evaluate(share => { const h = [...document.querySelectorAll('#page h2')].find(e => e.innerText === 'Updates'), bar = $('bar').offsetHeight; window.scrollTo(0, h.getBoundingClientRect().top + scrollY - bar - share * (innerHeight - bar)); }, share); await rest(700); await turn(800, 360);
        const [t, u, h] = await updates(); is(`turned: "Updates" from ${share * 100}% down the window stays in view`, t >= 0 && u <= h, [t, u, h]); await turn(360, 800);
    }
    // A long text is one part, many windows tall
    await p.evaluate(() => open('licence', { id: 'gpl-2' })); await rest(700); await p.evaluate(() => { document.querySelector('pre').textContent = Array.from({ length: 600 }, (_, n) => `line ${n} of a long list of messages from the server`).join('\n'); });
    const line = () => p.evaluate(() => { const r = document.caretRangeFromPoint(innerWidth / 2, ($('bar').offsetHeight + innerHeight) / 2); return r.startContainer.textContent.slice(0, r.startOffset).split('\n').length - 1; });
    for (const share of [0.03, 0.95]) {
        await p.evaluate(share => window.scrollTo(0, share * (document.documentElement.scrollHeight - innerHeight)), share); await rest(700); const up = await line(); await turn(800, 360); const side = await line();
        is(`turned: a long text keeps its place, ${share * 100}% down`, Math.abs(side - up) <= 3, [up, side]); await turn(360, 800);
    }
    await p.evaluate(() => open('phone', {})); await rest(700);
    await p.evaluate(() => ACTS.user('', {}, 'media')); await p.type('[name=username]', 'boss'); await p.focus('[name=again]'); await p.keyboard.type('pw12'); await turn(800, 360); await turn(360, 800); await turn(800, 360);
    is('turned: the dialog keeps its words and the focus', await p.evaluate(() => document.querySelector('[name=username]').value + document.activeElement.name + document.activeElement.value) === 'bossagainpw12');
    await edges(p, { bottom: 200 }); const [t, u] = await p.evaluate(() => { const r = document.activeElement.getBoundingClientRect(); return [r.top, r.bottom]; }); is('with the keyboard open, the field being filled shows', t >= 24 && u <= 160, [t, u]);
    is('the keyboard does not squeeze the rail', await p.evaluate(() => $('rail').scrollHeight <= $('rail').clientHeight)); is('no error on the page', !p.errors.length, p.errors);
    // A choice that the phone cannot save, and a button that cannot be undone
    const q = await visit(b, UI, { width: 360, height: 800, state: 'full' }), shown = () => q.evaluate(() => document.querySelector('[data-act="set"]').getAttribute('aria-checked'));
    await q.evaluate(() => open('phone', {})); const stood = await shown(); await q.evaluate(() => { const call = Hub.call; Hub.call = (id, what, a) => what === 'set' ? app.answer(id, false, 'No room') : call(id, what, a); document.querySelector('[data-act="set"]').click(); }); await rest(300);
    is('a switch goes back when its choice was not saved, and says why', await shown() === stood && await q.evaluate(() => document.body.innerText.includes('No room')), [stood, await shown()]);
    for (const theme of ['dark', 'light']) {
        const r = await visit(b, UI, { width: 360, height: 800, state: 'full', theme }), colour = k => r.evaluate(k => { const e = document.createElement('i'); e.style.color = `var(${k})`; document.body.append(e); return getComputedStyle(e).color; }, k);
        await r.evaluate(async () => { open('people', { id: 'media' }); await refresh(); ACTS.refuse(newcomers.media[0].id, {}, 'media'); }); await rest(300); await r.screenshot({ path: `${OUT}/refuse-${theme}.png` });
        is(`${theme}: the button that refuses stands out`, await r.evaluate(() => getComputedStyle(document.querySelector('#sheet .main')).backgroundColor) === await colour('--negative'));
    }
} finally { await b.close(); }
console.log(bad ? `${bad} failed` : 'all good'); process.exit(bad ? 1 : 0);
