// Draws the README's bands (docs/images/readme/*.webp), each for a wide page and for a phone.
// The dashboard pictures in them come from shots.js beside this file.
// Run from anywhere: node scripts/readme-art/make.js  (needs Playwright with Chromium, and
// Python's Pillow, which writes the WebP files). The words here are the bands' alt text in
// README.md too: change both.
const { chromium } = require('playwright');
const { execFileSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const root = path.resolve(__dirname, '../..');
const out = path.join(root, 'docs/images/readme');
const data = (file, type) => `data:${type};base64,${fs.readFileSync(path.join(root, file)).toString('base64')}`;
const font = data('app/wwwroot/fonts/InterVariable.woff2', 'font/woff2');
const wave = fs.readFileSync(path.join(root, 'app/Assets/flakyfy_logo.svg'), 'utf8');
const wavePath = wave.match(/ d="([^"]+)"/)[1];

// A dashboard picture, cut to one part of the page: x, y, width and height in its own pixels.
const shot = (name, x, y, w, h) => `<div class="shot"><svg viewBox="${x} ${y} ${w} ${h}">
  <image href="${data(`docs/images/dashboard/${name}.webp`, 'image/webp')}" width="1440" height="900"/></svg></div>`;
// A list cover: its name in white over a painted ground.
const cover = (name, a, b, c) => `<div class="cover" style="background:radial-gradient(circle at 80% 15%,${a} 0,transparent 55%),
  radial-gradient(circle at 10% 90%,${b} 0,transparent 60%),${c}"><b>${name}</b></div>`;
const covers = [
  cover('Discover Weekly', '#ffb457', '#d6336c', '#6a1b4d'),
  cover('New Releases', '#7bdff2', '#2b59c3', '#16305e'),
  cover('Popular right now', '#f9f871', '#1f9d73', '#0d4d43'),
  cover('Deep Cuts', '#ff8f70', '#7048e8', '#2c1a5a'),
].join('');
const stations = [
  cover('Your Radio', '#5eead4', '#0e7490', '#0b3b4d'),
  cover('Rediscover', '#ffd6a5', '#c2410c', '#5b1a12'),
  cover('Rock Mix', '#fca5a5', '#9f1239', '#3b0a1e'),
  cover('90s Mix', '#c4b5fd', '#1d4ed8', '#1a1c55'),
].join('');
// Two covers side by side: one owned, and one from outside with the wave its cover carries.
const badge = `<svg class="badge" viewBox="60 60 904 904"><path d="${wavePath}" fill="none" stroke="#22C3A6" stroke-width="80" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
const pair = `<div class="grid pair"><div>${cover('', '#ffd166', '#ef476f', '#5a189a')}<p>In your library</p></div>
  <div>${cover('', '#90e0ef', '#3a86ff', '#14213d').replace('<b>', badge + '<b>')}<p>Plays right away</p></div></div>`;

const page = (name, title, words) => `<figure>${shot(name, 0, 0, 1440, 900)}<figcaption><b>${title}</b> ${words}</figcaption></figure>`;

const points = (list) => `<div class="points">${list.map(([h, p]) => `<div><h3>${h}</h3><p>${p}</p></div>`).join('')}</div>`;
const feature = (title, lead, art, list, flip) =>
  `<div class="top ${flip ? 'flip' : ''}"><div class="say"><h2>${title}</h2><p class="lead">${lead}</p></div>${art}</div>${points(list)}`;

const bands = {
  hero: ['#071a18', `<div class="hero"><svg class="wave" viewBox="60 170 904 690" preserveAspectRatio="none">
      <path d="${wavePath}" fill="none" stroke="#22C3A6" stroke-width="34" stroke-linecap="round" stroke-linejoin="round"/></svg>
      <h1>Flakyfy</h1></div>`],
  covers: ['#0b2622', `<div class="covers">${covers}</div>`],
  intro: ['#0f766a', `<div class="intro"><h2 class="big">Any song.<br>Your server.</h2>
      <p class="lead">Search for a song and it plays, whether you own it or not. Press the heart, and it becomes a file in your library: tagged, with its cover and lyrics, and yours to keep.</p>
      <p class="lead strong">Flakyfy is a server, not a player. It sits in front of Navidrome, and the music app you already use gets all of this.</p></div>`],
  play: ['#12305c', feature('Play what you don’t own yet', 'Your own music comes first. Everything else is right below it.',
    pair, [
      ['One search', 'Your library, then the songs and albums you don’t have. Outside songs stream from YouTube the moment you pick them.'],
      ['Whole artist pages', 'Albums, EPs and singles beside the ones you own, and the tracks missing from an album you have in part.'],
      ['Bring your playlists', 'From Spotify, Apple Music, YouTube Music, TIDAL, Deezer and more. Stream them, or let Flakyfy fetch the missing songs a few an hour.'],
      ['Easy to tell apart', 'Covers of songs outside your library carry the Flakyfy wave. Your own never do.'],
    ])],
  keep: ['#7a2e1d', feature('A heart keeps it', 'FLAC first, checked before it is filed.',
    shot('fetched', 308, 566, 470, 112), [
      ['Your sources, your order', 'Soulseek, your own Lidarr, Mornye and YouTube, tried from top to bottom until one has it.'],
      ['The right recording', 'Downloads are checked by their sound. A “lossless” file made from an MP3 is caught, and doubtful ones wait for your answer.'],
      ['Filed properly', 'Full tags, a large cover, synced lyrics and ReplayGain, in the folder layout you choose.'],
      ['Better later', 'Better quality lists every song that is not lossless and looks for a higher quality copy.'],
    ], true)],
  discover: ['#4a2168', feature('Radio that learns', 'Stations and lists from what you actually play.',
    `<div class="grid">${stations}</div>`, [
      ['Your stations', 'Your Radio, discovery, artist and genre stations, for each listener on their own.'],
      ['Made for you', 'New Releases, Rediscover and Deep Cuts, new every day, and a Discover Weekly list.'],
      ['Four sources', 'Last.fm, YouTube Music, ListenBrainz and Sounds alike, Flakyfy’s own analysis of your files.'],
      ['Mixes and charts', 'Genre, decade, year and artist mixes from your library, and what is popular in your country.'],
    ])],
  dashboard: ['#1c2430', feature('One page runs it all', 'Every setting, every download, every service, in your browser.',
    shot('listening', 300, 72, 400, 250), [
      ['Status at a glance', 'What still needs setting up, where to point your apps, and whether every service answers.'],
      ['Listening', 'Hours, plays and most played artists, for everyone on the server.'],
      ['Family', 'Everyone gets a login, stations and, if you like, a library of their own.'],
      ['Updates', 'A new release shows up by itself. With the helper, one button installs it.'],
    ], true)],
  apps: ['#8a3b12', `<div class="intro"><h2>Pick your app</h2><p class="lead">Any Subsonic app works. These are our favourites.</p>
      <div class="apps"><div><h3>iPhone and iPad</h3><p class="app"><i>A</i>Arpeggi</p><p class="app"><i>A</i>Aura</p></div>
      <div><h3>Android</h3><p class="app"><i class="s">S</i>Octo for Android</p></div></div></div>`],
  overview: ['#141a24', `<div class="over"><div class="hold">${shot('status', 0, 0, 1440, 900)}
      <div class="shot hand"><svg viewBox="0 0 390 844"><image href="${data('docs/images/dashboard/phone.webp', 'image/webp')}" width="390" height="844"/></svg></div></div>
      <div class="two">${page('listening', 'Listening.', 'Who plays what, and how much.')}${page('fetched', 'Fetched songs.', 'What is on its way, and what landed.')}</div></div>`],
  start: ['#22c3a6', `<div class="start"><h2 class="big">Get Flakyfy</h2>
      <p class="lead">A computer that stays on, Docker, and one script. It works with the Navidrome you have, or starts one for you.</p></div>`],
};

const css = `@font-face{font-family:Inter;src:url(${font});font-weight:100 900}
*{box-sizing:border-box;margin:0}body{font-family:Inter;color:#fff;-webkit-font-smoothing:antialiased}
#band{width:900px}figure b{font-weight:700}figcaption{font-size:18px;line-height:1.4;margin-top:14px;opacity:.9}
.over{padding:44px}.hold{position:relative;padding-right:96px}.hand{position:absolute;right:0;bottom:-28px;width:176px;border-radius:22px;border:3px solid #39414f}
.two{display:grid;grid-template-columns:1fr 1fr;gap:28px;margin-top:64px}.apps{display:grid;grid-template-columns:1fr 1fr;gap:28px 44px;margin-top:40px}
.app{display:flex;align-items:center;gap:16px;font-size:26px;font-weight:650;margin-top:16px}.app i{font-style:normal;font-weight:800;width:52px;height:52px;border-radius:12px;display:grid;place-items:center;background:#ffb457;color:#3b1604}.app i.s{background:#5eead4;color:#04201b}
.phone .over{padding:26px}.phone .hold{padding-right:44px}.phone .hand{width:104px;border-radius:14px;bottom:-40px}.phone .two{grid-template-columns:1fr;margin-top:68px}.phone .apps{grid-template-columns:1fr}.cover{position:relative}.badge{position:absolute;right:10px;top:10px;width:44px;background:#04201bcc;border-radius:50%;padding:4px}.pair p{font-size:18px;font-weight:600;margin-top:12px}h2{font-size:46px;line-height:1.08;letter-spacing:-.03em;font-weight:750}.big{font-size:76px;line-height:1}
.lead{font-size:23px;line-height:1.42;opacity:.86;margin-top:18px}.strong{font-weight:650;opacity:1}
.hero{position:relative;height:330px;display:flex;align-items:center;justify-content:center;overflow:hidden}
.hero h1{font-size:212px;letter-spacing:-.055em;font-weight:800;line-height:1;position:relative}
.wave{position:absolute;inset:18px -10px;width:920px;height:294px;opacity:.5}
.covers{display:grid;grid-template-columns:repeat(4,1fr);gap:20px;padding:36px}
.cover{aspect-ratio:1;border-radius:14px;padding:14px;display:flex;align-items:flex-end;overflow:hidden;box-shadow:0 10px 30px #0005}
.cover b{font-size:24px;line-height:1.05;letter-spacing:-.02em;font-weight:750;text-shadow:0 1px 10px #0007}
.intro,.start{padding:72px 56px}.top{display:grid;grid-template-columns:1fr 1fr;gap:44px;align-items:center;padding:60px 56px 44px}
.flip .say{order:2}.shot{border-radius:14px;overflow:hidden;box-shadow:0 18px 50px #0007;border:1px solid #fff2}.shot svg{display:block;width:100%}
.grid{display:grid;grid-template-columns:1fr 1fr;gap:16px}
.points{display:grid;grid-template-columns:1fr 1fr;gap:32px 44px;padding:44px 56px 56px;background:#0003}
h3{font-size:21px;font-weight:700;letter-spacing:-.01em}.points p{font-size:18px;line-height:1.45;opacity:.84;margin-top:6px}
.start{color:#04201b}.start .lead{opacity:1}
.phone #band{width:420px}.phone h2{font-size:38px}.phone .big{font-size:54px}.phone .lead{font-size:20px}
.phone .hero{height:190px}.phone .hero h1{font-size:104px}.phone .wave{inset:20px -10px;width:440px;height:150px}
.phone .covers{grid-template-columns:1fr 1fr;padding:24px;gap:14px}.phone .intro,.phone .start{padding:48px 26px}
.phone .top{grid-template-columns:1fr;gap:28px;padding:44px 26px 32px}.phone .flip .say{order:0}
.phone .points{grid-template-columns:1fr;gap:24px;padding:32px 26px 40px}.phone h3{font-size:20px}.phone .points p{font-size:18px}`;

(async () => {
  const browser = await chromium.launch();
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'readme-art-'));
  fs.mkdirSync(out, { recursive: true });
  for (const phone of [false, true]) {
    const page = await browser.newPage({ viewport: { width: phone ? 420 : 900, height: 900 }, deviceScaleFactor: 2 });
    for (const [name, [ground, html]] of Object.entries(bands)) {
      await page.setContent(`<style>${css}</style><body class="${phone ? 'phone' : ''}"><div id="band" style="background:${ground}">${html}</div></body>`);
      await page.evaluate(() => document.fonts.load('700 20px Inter').then(() => document.fonts.ready));
      // Whole pixels, so no light line shows between two bands.
      await page.evaluate(() => { const b = document.getElementById('band'); const h = Math.ceil(b.getBoundingClientRect().height); b.style.height = `${h}px`; b.style.overflow = 'hidden'; const last = b.querySelector('.points'); if (last) last.style.paddingBottom = '60px'; });
      const png = path.join(tmp, 'band.png');
      await page.locator('#band').screenshot({ path: png });
      const file = path.join(out, `${name}${phone ? '-phone' : ''}.webp`);
      execFileSync('python3', ['-c', 'import sys;from PIL import Image;Image.open(sys.argv[1]).convert("RGB").save(sys.argv[2],quality=86,method=6)', png, file]);
    }
  }
  await browser.close();
  fs.rmSync(tmp, { recursive: true });
})();
