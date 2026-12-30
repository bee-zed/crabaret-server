// Home videos, music videos and a mixed library, seen from outside: what each of three test trees is
// shown as (types, names, parents, artists, albums, dates, and what is not shown), and how the app
// interface behaves with them. The table below is that of kinds-expected.md beside the trees.
// usage: check-kinds.mjs <server program> <folder that holds HomeVideos/, MusicVideos/ and Mixed/>
// The trees are only read. Everything stays on 127.0.0.1.
import { spawn } from 'node:child_process'; import fs from 'node:fs'; import http from 'node:http'; import os from 'node:os'; import path from 'node:path';
process.env.UPDATE_FILE ??= 'http://127.0.0.1:9/'; // tests ask GitHub nothing
const [, , PROGRAM, TREES] = process.argv, rest = ms => new Promise(z => setTimeout(z, ms)), port = 8095, U = `http://127.0.0.1:${port}`, TOKEN = 'test-token-0123456789';
let bad = 0, good = 0; const is = (n, a, b) => { const ok = JSON.stringify(a) === JSON.stringify(b); if (ok) good++; else bad++; console.log(ok ? 'ok  ' : 'FAIL', n, ok ? '' : `got ${JSON.stringify(a)?.slice(0, 600)} wanted ${JSON.stringify(b)?.slice(0, 600)}`); };

// [file or folder, type, name, what holds it ('' = the library), more]. A row without a type is not shown.
// more: date, year, artists, album, plot, picture (the file that is shown)
const HOME = [
    ['2019', 'Folder', '2019', ''], ['2019/Summer', 'Folder', 'Summer', '2019'],
    ['2019/Summer/clip 001.mp4', 'Video', 'clip 001', 'Summer', { date: '2019-07-14', year: 2019, subtitles: ['eng'] }],
    ['2019/Summer/clip 001.en.srt'], ['2019/Summer/clip 002.mkv', 'Video', 'clip 002', 'Summer', { date: '2019-08-03', year: 2019 }],
    ['2019/Summer/photo.png'], ['2019/Birthday_part1.mp4', 'Video', 'Birthday_part1', '2019'], ['2019/Birthday_part2.mp4', 'Video', 'Birthday_part2', '2019'],
    ['One', 'Folder', 'One', ''], ['One/only.mp4', 'Video', 'only', 'One'],
    ['Named', 'Folder', 'Named', ''], ['Named/a.mp4', 'Video', 'A named clip', 'Named', { date: '2018-05-20', year: 2018, plot: 'A test plot for a home video, written by hand.', picture: true }],
    ['Named/a.nfo'], ['Named/a-poster.jpg'],
    ['Deep', 'Folder', 'Deep', ''], ['Deep/1', 'Folder', '1', 'Deep'], ['Deep/1/2', 'Folder', '2', '1'], ['Deep/1/2/3', 'Folder', '3', '2'], ['Deep/1/2/3/deep.mp4', 'Video', 'deep', '3'],
    ['Empty', 'Folder', 'Empty', ''], ['Empty/only text.txt'], ['picture.jpg'], ['notes.txt'],
    ['no date.avi', 'Video', 'no date', ''], ['Long walk.mp4', 'Video', 'Long walk', ''],
];
const A = ['Artist A'];
const MUSIC = [
    ['Artist A', 'Folder', 'Artist A', ''],
    ['Artist A/Song One.mp4', 'MusicVideo', 'Song One', 'Artist A', { artists: A, album: 'First Album', date: '2015-01-01', year: 2015 }],
    ['Artist A/First Album'],
    ['Artist A/First Album/Song Two.mkv', 'MusicVideo', 'Song Two (nfo title)', 'Artist A', { artists: ['Artist A', 'Guest B'], album: 'Nfo Album', year: 2012 }],
    ['Artist A/First Album/Song Two.nfo'], ['Loose Song.mp4', 'MusicVideo', 'Loose Song', ''],
    ['Artist B', 'Folder', 'Artist B', ''], ['Artist B/Artist B - One.mp4', 'MusicVideo', 'Artist B - One', 'Artist B'], ['Artist B/Artist B - Two.mp4', 'MusicVideo', 'Artist B - Two', 'Artist B'],
    ['Single'], ['Single/Single.mp4', 'MusicVideo', 'Single', '', { picture: true }], ['Single/poster.jpg'],
    ['Solo'], ['Solo/Other Name.mkv', 'MusicVideo', 'Other Name', ''],
    ['With Sub'], ['With Sub/Clip.mp4', 'MusicVideo', 'Clip', ''], ['With Sub/Extra'], ['With Sub/Extra/Second.mp4'],
    ['With More', 'Folder', 'With More', ''], ['With More/Lead.mp4', 'MusicVideo', 'Lead', 'With More'], ['With More/More'], ['With More/More/Third.mp4', 'MusicVideo', 'Third', 'With More'],
    ['Tagged.webm', 'MusicVideo', 'Tagged', ''],
];
const SHOW = 'Show With Seasons', NFO = 'Show With Nfo';
const MIXED = [
    ['Film (2001)/Film (2001).mp4', 'Movie', 'Film', '', { year: 2001 }], ['Loose Film (2002).mkv', 'Movie', 'Loose Film', '', { year: 2002 }],
    [SHOW, 'Series', SHOW, ''], [`${SHOW}/Season 01`, 'Season', 'Season 1', SHOW], [`${SHOW}/Season 02`, 'Season', 'Season 2', SHOW],
    [`${SHOW}/Season 01/${SHOW} S01E01.mkv`, 'Episode', 'Episode 1', 'Season 1'], [`${SHOW}/Season 01/${SHOW} S01E02.mkv`, 'Episode', 'Episode 2', 'Season 1'], [`${SHOW}/Season 02/${SHOW} S02E01.mkv`, 'Episode', 'Episode 1', 'Season 2'],
    // No folder of its own: the server gives it a place of its own making
    [NFO, 'Series', NFO, ''], [`${NFO}/season-1`, 'Season', 'Season 1', NFO], [`${NFO}/S01E01.mkv`, 'Episode', 'Episode 1', 'Season 1'], [`${NFO}/S01E02.mkv`, 'Episode', 'Episode 2', 'Season 1'],
    [`${NFO}/tvshow.nfo`],
    ['Episodes Without Season Folder/S01E01.mkv', 'Movie', 'S01E01', ''], ['Episodes Without Season Folder/S01E02.mkv', 'Movie', 'S01E02', ''],
    ['Two Films/Alpha (1999).mp4', 'Movie', 'Alpha', '', { year: 1999 }], ['Two Films/Beta (2003).mp4', 'Movie', 'Beta', '', { year: 2003 }],
    ['Collection/Part One (2005)/Part One (2005).mp4', 'Movie', 'Part One', '', { year: 2005 }],
];
const LIBRARIES = [['HomeVideos', 'homevideos', HOME], ['MusicVideos', 'musicvideos', MUSIC], ['Mixed', 'mixed', MIXED]];

const roots = Object.fromEntries(LIBRARIES.map(([n]) => [n, fs.realpathSync(path.join(TREES, n))]));
// Every file of the trees has its row, but for the extra that the table does not list apart
for (const [name, , table] of LIBRARIES) {
    const files = fs.readdirSync(roots[name], { recursive: true, withFileTypes: true }).filter(e => e.isFile()).map(e => path.relative(roots[name], path.join(e.parentPath, e.name)));
    is(`${name}: the table speaks of every file`, files.filter(f => !table.some(r => r[0] === f)), []);
}
const W = fs.mkdtempSync(os.homedir() + '/.local/share/jellyfin-dev/check-'), D = W + '/data'; fs.mkdirSync(D);
let server, tmdb, token = '';
const stop = async () => { const s = server; server = null; if (s) { const end = new Promise(z => s.on('exit', z)); s.kill(); await end; } };
// Nothing is asked online: TMDB is nowhere, or a stand-in on this computer
const start = async (config, database = 'http://127.0.0.1:9') => {
    fs.writeFileSync(D + '/config.json', JSON.stringify({ port, address: '127.0.0.1', discovery: false, checkUpdates: false, ...config }));
    server = spawn(PROGRAM, ['--data', D], { env: { ...process.env, MODULE_TOKEN: TOKEN, TMDB_API: database }, stdio: 'ignore' });
    for (let i = 0; ; i++) { try { if ((await fetch(U + '/health')).ok) break; } catch { /* not yet */ } if (i > 100) throw new Error('the server does not start'); await rest(100); }
};
const send = async (m, q, d, auth) => { const r = await fetch(U + q, { method: m, headers: { 'Content-Type': 'application/json', Authorization: auth ?? `MediaBrowser Client="t", Device="t", DeviceId="t", Version="1"${token ? `, Token="${token}"` : ''}` }, body: d && JSON.stringify(d) }), x = await r.text(); let j; try { j = JSON.parse(x); } catch { j = x; } return { s: r.status, j }; };
const get = async q => (await send('GET', q)).j;
try {
    await new Promise(z => { const a = spawn(PROGRAM, ['--data', D, '--add-user', 'boss'], { stdio: ['pipe', 'ignore', 'ignore'] }); a.stdin.end('pw1234\n'); a.on('exit', z); });
    await start({ libraries: LIBRARIES.map(([name, kind]) => ({ name, kind, paths: [roots[name]] })) });
    token = (await send('POST', '/Users/AuthenticateByName', { Username: 'boss', Pw: 'pw1234' })).j.AccessToken;
    let views; for (let i = 0; i < 100; i++) { const s = (await send('GET', '/_module/status', null, 'Bearer ' + TOKEN)).j; if (s.scan.finishedAt && !s.scan.running) break; await rest(100); }
    views = (await get('/UserViews')).Items; const view = Object.fromEntries(views.map(v => [v.Name, v.Id]));
    is('the three views and their kinds', views.map(v => [v.Name, v.CollectionType ?? null]).sort(), [['HomeVideos', 'homevideos'], ['Mixed', null], ['MusicVideos', 'musicvideos']]);
    is('the mixed view has no CollectionType at all', 'CollectionType' in views.find(v => v.Name === 'Mixed'), false);
    is('virtual folders', (await get('/Library/VirtualFolders')).map(v => [v.Name, v.CollectionType]).sort(), [['HomeVideos', 'homevideos'], ['Mixed', 'mixed'], ['MusicVideos', 'musicvideos']]);

    // What each tree is shown as, line by line
    const all = {};
    for (const [name, , table] of LIBRARIES) {
        const items = (await get(`/Items?parentId=${view[name]}&recursive=true&fields=Path,ParentId,Overview,MediaStreams`)).Items; all[name] = items;
        const names = Object.fromEntries(items.map(i => [i.Id, i.Name])); names[view[name]] = '';
        const at = i => path.relative(roots[name], i.Path);
        for (const [file, type, title, holds, more = {}] of table) {
            const found = items.filter(i => at(i) === file);
            if (!type) { is(`${name}: ${file}: not shown`, found.map(i => i.Type), []); continue; }
            const i = found[0] ?? {};
            const got = { n: found.length, type: i.Type, name: i.Name, holds: names[i.ParentId], date: i.PremiereDate?.slice(0, 10) ?? '', year: i.ProductionYear ?? null };
            const want = { n: 1, type, name: title, holds, date: more.date ?? '', year: more.year ?? null };
            if (type === 'MusicVideo') { Object.assign(got, { artists: i.Artists, items: i.ArtistItems?.map(a => a.Name), album: i.Album ?? '', albumArtist: ('AlbumArtist' in i) || ('AlbumArtists' in i) }); Object.assign(want, { artists: more.artists ?? [], items: more.artists ?? [], album: more.album ?? '', albumArtist: false }); }
            if (more.plot) { got.plot = i.Overview; want.plot = more.plot; }
            if (name !== 'Mixed') { got.picture = !!i.ImageTags?.Primary; want.picture = !!more.picture; }
            if (more.subtitles) { got.subtitles = i.MediaStreams?.filter(s => s.IsExternal).map(s => s.Language); want.subtitles = more.subtitles; }
            is(`${name}: ${file}: ${type} "${title}"`, got, want);
        }
        is(`${name}: nothing else is shown`, items.map(at).sort(), table.filter(r => r[1]).map(r => r[0]).sort());
    }
    is('a mixed library has no Folder and no plain Video', all.Mixed.filter(i => i.Type === 'Folder' || i.Type === 'Video'), []);

    // Browsing
    const direct = async (id, more = '') => (await get(`/Items?parentId=${id}${more}`)).Items;
    is('home videos: direct children, folders first', (await direct(view.HomeVideos, '&sortBy=IsFolder,SortName')).map(i => i.Name), ['2019', 'Deep', 'Empty', 'Named', 'One', 'Long walk', 'no date']);
    is('home videos: recursive', (await get(`/Items?parentId=${view.HomeVideos}&recursive=true`)).TotalRecordCount, 18);
    is('music videos: direct children, folders first', (await direct(view.MusicVideos, '&sortBy=IsFolder,SortName')).map(i => i.Name), ['Artist A', 'Artist B', 'With More', 'Clip', 'Loose Song', 'Other Name', 'Single', 'Tagged']);
    const id = (lib, name) => all[lib].find(i => i.Name === name).Id;
    const one = async i => get(`/Items/${i}?fields=ChildCount,RecursiveItemCount`);
    const y = id('HomeVideos', '2019'); let f = await one(y);
    is('a folder: what is in it, directly and below', [f.ChildCount, f.RecursiveItemCount, f.UserData.Played, f.UserData.UnplayedItemCount], [3, 4, false, 4]);
    f = await one(id('HomeVideos', 'Empty'));
    is('an empty folder has nothing left to watch', [f.ChildCount, f.UserData.Played, f.UserData.UnplayedItemCount], [0, true, 0]);
    is('marking a folder watched', (await send('POST', `/UserPlayedItems/${y}`)).s, 200);
    f = await one(y);
    is('... marks all below it', [f.UserData.Played, f.UserData.UnplayedItemCount, (await get(`/Items?parentId=${y}&recursive=true&includeItemTypes=Video`)).Items.map(i => i.UserData.Played)], [true, 0, [true, true, true, true]]);
    await send('DELETE', `/UserPlayedItems/${y}`);
    is('... and unmarking it takes that back', (await one(y)).UserData.UnplayedItemCount, 4);

    // Watching, short and long
    const stopAt = (i, seconds) => send('POST', '/Sessions/Playing/Stopped', { ItemId: i, PositionTicks: seconds * 1e7 });
    const short = id('HomeVideos', 'clip 001'), long = id('HomeVideos', 'Long walk'), song = id('MusicVideos', 'Loose Song');
    for (const [i, s] of [[short, 6], [long, 100], [song, 6]]) await stopAt(i, s);
    let u = (await one(short)).UserData;
    is('a short video stopped half way counts as watched and keeps no position', [u.Played, u.PlaybackPositionTicks], [true, 0]);
    u = (await one(long)).UserData;
    is('a long one keeps its position', [u.Played, u.PlaybackPositionTicks], [false, 1e9]);
    is('Continue watching', (await get('/UserItems/Resume?mediaTypes=Video')).Items.map(i => i.Name), ['Long walk']);
    is('... also asked of its library', (await get(`/UserItems/Resume?parentId=${view.HomeVideos}`)).Items.map(i => i.Name), ['Long walk']);

    // Latest, search, favourites, Identify
    const latest = async lib => get(`/Items/Latest?parentId=${view[lib]}&limit=30&isPlayed=false`);
    is('Latest of home videos: videos only', [...new Set((await latest('HomeVideos')).map(i => i.Type))], ['Video']);
    is('Latest of music videos', [...new Set((await latest('MusicVideos')).map(i => i.Type))], ['MusicVideo']);
    const mixed = await latest('Mixed');
    is('Latest of a mixed library groups episodes under their series', [mixed.filter(i => i.Type === 'Episode').length, mixed.filter(i => i.Type === 'Series').map(i => i.Name).sort()], [0, [NFO, SHOW]]);
    const search = async t => (await get(`/Items?recursive=true&searchTerm=${encodeURIComponent(t)}`)).Items.map(i => `${i.Type} ${i.Name}`).sort();
    is('search finds home videos', await search('clip 00'), ['Video clip 001', 'Video clip 002']);
    is('search finds music videos by name', await search('song two'), ['MusicVideo Song Two (nfo title)']);
    is('search does not look at artists, as in Jellyfin', await search('guest'), []);
    const guest = all.MusicVideos.find(i => i.Name.startsWith('Song Two')).ArtistItems[1];
    is('an artist is an item', [(await get(`/Items/${guest.Id}`)).Type, (await get(`/Items?recursive=true&artistIds=${guest.Id}`)).Items.map(i => i.Name)], ['MusicArtist', ['Song Two (nfo title)']]);
    await send('POST', `/UserFavoriteItems/${long}`); await send('POST', `/UserFavoriteItems/${song}`);
    is('favourites', (await get('/Items?recursive=true&filters=IsFavorite')).Items.map(i => i.Name).sort(), ['Long walk', 'Loose Song']);
    is('suggestions are films and series', [...new Set((await get('/Items/Suggestions?limit=50')).Items.map(i => i.Type))].sort(), ['Movie', 'Series']);
    for (const [lib, name] of [['HomeVideos', 'clip 001'], ['MusicVideos', 'Loose Song']])
        is(`no Identify for a ${lib === 'HomeVideos' ? 'Video' : 'MusicVideo'}`, (await send('POST', `/Items/RemoteSearch/Apply/${id(lib, name)}`, { ProviderIds: { Tmdb: '1' } })).s, 400);

    // Next up in a mixed library
    const first = all.Mixed.find(i => path.relative(roots.Mixed, i.Path) === `${SHOW}/Season 01/${SHOW} S01E01.mkv`);
    await send('POST', `/UserPlayedItems/${first.Id}`);
    is('Next up in a mixed library', (await get(`/Shows/NextUp?parentId=${view.Mixed}`)).Items.map(i => [i.SeriesName, i.ParentIndexNumber, i.IndexNumber]), [[SHOW, 1, 2]]);

    // Counts
    const c = await get('/Items/Counts');
    is('counts', [c.MovieCount, c.SeriesCount, c.EpisodeCount, c.MusicVideoCount, c.ItemCount], [7, 2, 5, 11, 7 + 2 + 5 + 11 + 9 + 12]);
    const status = (await send('GET', '/_module/status', null, 'Bearer ' + TOKEN)).j;
    is('overview', [status.videos, status.musicVideos, status.scan.problems], [9, 11, []]);
    const numbers = l => Object.fromEntries(l.map(x => [x.name, x.items]));
    is('number of items in the settings', numbers((await get('/Crabaret/Settings')).values.libraries), { HomeVideos: 9, MusicVideos: 11, Mixed: 9 });
    is('... and in the overview', numbers(status.libraries), { HomeVideos: 9, MusicVideos: 11, Mixed: 9 });

    // Lookups and Identify in a mixed library: one film and one series of the tree, and a stand-in for The Movie Database
    await stop();
    const M = W + '/media'; for (const n of ['Film (2001)', SHOW]) fs.cpSync(path.join(roots.Mixed, n), path.join(M, n), { recursive: true });
    const known = (id, title, k) => ({ id, title, name: title, release_date: '2001-01-01', first_air_date: '2001-01-01', overview: `About number ${id}.`, poster_path: null, backdrop_path: null, genres: [{ name: k }], credits: { cast: [], crew: [] } });
    const films = { 1: known(1, 'Film', 'wrong'), 2: known(2, 'Film', 'right') }, shows = { 10: known(10, SHOW, 'wrong'), 20: known(20, SHOW, 'right') };
    tmdb = http.createServer((q, r) => { const p = new URL(q.url, 'http://x').pathname; let m, v;
        if (p === '/search/movie') v = { results: Object.values(films) }; else if (p === '/search/tv') v = { results: Object.values(shows) };
        else if ((m = p.match(/^\/movie\/(\d+)$/))) v = films[m[1]]; else if ((m = p.match(/^\/tv\/(\d+)$/))) v = shows[m[1]];
        else if ((m = p.match(/^\/tv\/(\d+)\/season\/(\d+)$/))) v = { overview: 'A season', episodes: [1, 2].map(n => ({ episode_number: n, name: `${shows[m[1]].genres[0].name} episode ${n}`, overview: 'words' })) };
        r.writeHead(v ? 200 : 404, { 'content-type': 'application/json' }); r.end(JSON.stringify(v ?? {})); });
    await new Promise(z => tmdb.listen(port + 1, '127.0.0.1', z));
    await start({ tmdbKey: 'k'.repeat(32), libraries: [{ name: 'One of each', kind: 'mixed', paths: [M] }] }, `http://127.0.0.1:${port + 1}`);
    const settled = async () => { let quiet = 0; for (let i = 0; i < 200 && quiet < 4; i++) { await rest(120); const s = (await send('GET', '/_module/status', null, 'Bearer ' + TOKEN)).j, d = s.details; quiet = !s.scan.running && s.scan.finishedAt && (!d || d.problem || d.done >= d.total) ? quiet + 1 : 0; } };
    const items = async types => (await get(`/Items?recursive=true&includeItemTypes=${types}&fields=Overview,ProviderIds&sortBy=SortName`)).Items;
    const look = async () => { const [film] = await items('Movie'), [series] = await items('Series'), episodes = await items('Episode'); return { film, series, told: [film.Overview, series.Overview, [...new Set(episodes.map(e => e.Name.split(' ')[0]))]] }; };
    await settled(); let x = await look();
    is('a mixed library: film and series are looked up', x.told, ['About number 1.', 'About number 10.', ['wrong']]);
    for (const [what, item, choice] of [['film', x.film, '2'], ['series', x.series, '20']]) {
        is(`... Identify offers both kinds of number for the ${what}`, (await get(`/Items/${item.Id}/ExternalIdInfos`)).some(i => i.Key === 'Tmdb'), true);
        is(`... and takes the chosen ${what}`, (await send('POST', `/Items/RemoteSearch/Apply/${item.Id}`, { ProviderIds: { Tmdb: choice } })).s, 204);
        await settled();
    }
    x = await look();
    is('... which is then shown, with the series\' episodes', x.told, ['About number 2.', 'About number 20.', ['right']]);
} finally {
    await stop(); tmdb?.close();
    fs.rmSync(W, { recursive: true, force: true });
}
console.log(bad ? `${bad} FAILED, ${good} ok` : `all ${good} passed`); process.exit(bad ? 1 : 0);
