// Records a page until this program is told to stop (SIGTERM). usage: NODE_PATH=.. node record-page.mjs <address> <file.webm>
import { createRequire } from 'node:module'; import os from 'node:os';
const puppeteer = createRequire((process.env.NODE_PATH || os.homedir() + '/.local/share/jellyfin-dev/tools') + '/')('puppeteer-core'), [, , url, file] = process.argv;
const b = await puppeteer.launch({ executablePath: '/usr/bin/chromium-browser', headless: true, handleSIGTERM: false, handleSIGINT: false, args: ['--no-sandbox', '--no-first-run'] }), p = (await b.pages())[0]; await p.setViewport({ width: 1280, height: 720 }); await p.goto(url); const r = await p.screencast({ path: file }); console.log('recording');
await new Promise(z => { process.once('SIGTERM', z); process.once('SIGINT', z); }); await r.stop(); await b.close();
