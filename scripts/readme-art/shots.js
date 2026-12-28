// Takes the README's dashboard pictures (docs/images/dashboard/*.webp) from a running Flakyfy.
//   FLAKYFY=http://127.0.0.1:5274 node scripts/readme-art/shots.js
// Run it against an empty server started with ADMIN__SIGNIN=off. The pages are the server's own;
// what they show (songs, people, jobs) is made up here, and nothing is sent to the server.
const { chromium } = require('playwright');
const { execFileSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const base = process.env.FLAKYFY || 'http://127.0.0.1:5274';
const out = path.resolve(__dirname, '../../docs/images/dashboard');
const now = Date.now();
const ago = (minutes) => new Date(now - minutes * 60000).toISOString();

// Made-up songs: title, artist, album, genre, and the three colours of its cover.
const songs = [
  ['Paper Lanterns', 'Mira Vale', 'Static Bloom', 'Indie', '#ff9f5a', '#d6336c', '#3b1a5a'],
  ['Harbour Lights', 'Copper & Coast', 'Hours Between', 'Folk', '#7bdff2', '#2b59c3', '#0f2347'],
  ['Slow Orbit', 'Juno Field', 'Orbit Notes', 'Electronic', '#c4b5fd', '#6d28d9', '#1c1140'],
  ['Northern Hours', 'Tidelines', 'Tidelines', 'Ambient', '#a7f3d0', '#0f766a', '#06302b'],
  ['Glasshouse', 'The Late Trams', 'Night Service', 'Rock', '#fca5a5', '#b91c1c', '#3b0a0a'],
  ['Sunday Machine', 'Oda Lune', 'Soft Machines', 'Pop', '#fde68a', '#e07a2c', '#5b2110'],
  ['Kites', 'Pale Harbour', 'Low Tide', 'Indie', '#bae6fd', '#0ea5e9', '#0c3b52'],
  ['Velvet Static', 'Mira Vale', 'Static Bloom', 'Indie', '#f9a8d4', '#be185d', '#3f0a2a'],
].map(([title, artist, album, genre, a, b, c], i) => ({ id: `s${i}`, title, artist, album, genre, colors: [a, b, c] }));
const cover = (i) => `/api/admin/find/cover?id=s${i}`;
const art = (i) => {
  const [a, b, c] = songs[i].colors;
  const shape = [
    '<circle cx="190" cy="80" r="70" fill="url(#g)"/><path d="M0 210Q70 150 150 200T300 170V300H0Z" fill="#fff2"/>',
    '<path d="M0 190H300V300H0Z" fill="#0004"/><circle cx="150" cy="190" r="62" fill="url(#g)"/>',
    '<g fill="none" stroke="url(#g)" stroke-width="9"><circle cx="150" cy="150" r="40"/><circle cx="150" cy="150" r="75"/><circle cx="150" cy="150" r="112"/></g>',
    '<path d="M0 230L90 110L150 190L215 80L300 220V300H0Z" fill="url(#g)"/>',
  ][i % 4];
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 300" width="504" height="504"><defs><linearGradient id="g" x2="1" y2="1"><stop stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient><linearGradient id="k" x2="0.4" y2="1"><stop stop-color="${b}"/><stop offset="1" stop-color="${c}"/></linearGradient></defs><rect width="300" height="300" fill="url(#k)"/>${shape}</svg>`;
};

const wave = (n, at, swing, seed) => Array.from({ length: n }, (_, i) =>
  Math.max(0.2, +(at + swing * Math.sin(i / 2.3 + seed) + swing * 0.6 * Math.sin(i * 1.7 + seed * 3)).toFixed(2)));
const day = (back) => new Date(now - back * 86400000).toISOString().slice(0, 10);
const people = [['mira', 'Indie', 1.35, 1], ['joel', 'Electronic', 1.65, 2.2], ['oda', 'Folk', 1.95, 4]]
  .map(([name, topGenre, at, seed]) => { const perDay = wave(30, at, 0.6, seed); return { name, topGenre, perDay, hours: +perDay.reduce((a, b) => a + b).toFixed(1), plays: Math.round(at * 520) }; });
const perDay = Array.from({ length: 30 }, (_, i) => ({ date: day(29 - i), hours: +people.reduce((a, p) => a + p.perDay[i], 0).toFixed(2), plays: 90 }));
const hours = +perDay.reduce((a, d) => a + d.hours, 0).toFixed(1);
const plays = [412, 355, 291, 240, 198, 164];
const listening = {
  recording: true, keepDays: 365, ranges: [7, 30, 90, 365], timeZone: 'UTC', timeZoneName: 'UTC', utcOffsetMinutes: 0, people,
  rollup: {
    days: 30, hours, hoursBefore: +(hours * 0.89).toFixed(1), plays: 3214, uniqueSongs: 1240, artists: 311, libraryShare: 0.83, firstPlay: day(200), untaggedHours: 0,
    change: { kind: 'change', percent: 12 }, perDay,
    longestSession: { minutes: 187, start: ago(60 * 24 * 6), who: 'mira' }, bestStreak: 24, currentStreak: 9,
    hearted: [{ title: 'Slow Orbit', artist: 'Juno Field', songId: 's2' }],
    grid: Array.from({ length: 7 }, (_, d) => Array.from({ length: 24 }, (_, h) => (h < 6 ? 0 : Math.round(20 + 18 * Math.sin((h - 9) / 2.4 + d / 3) + (h > 17 ? 26 : 0) + (d > 4 ? 10 : 0))))),
    topArtists: [0, 1, 2, 3, 4, 5].map((i, k) => ({ name: songs[i].artist, songId: `s${i}`, plays: plays[k], minutes: plays[k] * 3 })),
    topSongs: [2, 0, 1, 6, 4, 5].map((i, k) => ({ title: songs[i].title, artist: songs[i].artist, songId: `s${i}`, plays: Math.round(plays[k] / 6), local: k !== 3 })),
    genres: [['Indie', 62], ['Electronic', 41], ['Folk', 26], ['Rock', 14], ['Pop', 9]].map(([name, h]) => ({ name, hours: h })),
    apps: [['Arpeggi', 'iphone', 0.44], ['Octo', 'android', 0.31], ['Aura', 'iphone', 0.15], ['Feishin', 'linux', 0.1]].map(([name, platform, share]) => ({ name, platform, share })),
  },
};

const job = (id, kind, page, title, done, total, unit, minutes, more) => ({ id, kind, page, title, done, total, unit, state: 'running', startedUtc: ago(minutes), ...more });
const activity = { signedIn: true, items: [
  job('imports:road', 'imports', 'imports', 'Importing "Road trip"', 96, 140, 'songs', 38),
  job('lossy:1', 'upgrades', 'lossy', 'Looking for higher quality', 12, 40, 'songs', 12, { detail: 'Harbour Lights' }),
  job('lyrics:1', 'lyrics', 'lyrics', 'Finding better lyrics', 310, 420, 'songs', 9),
  { id: 'covers:1', kind: 'covers', page: 'covers', title: 'Larger covers', state: 'done', detail: '58 covers replaced', finishedUtc: ago(4) },
  { id: 'genre:1', kind: 'genre', page: 'tags', title: 'Filled in genres', state: 'done', detail: '212 songs', finishedUtc: ago(26) },
] };

const fetchedMeta = [['flac', 'Soulseek', 31.4, 6, 'Heart', 'mira'], ['flac', 'Mornye', 28.1, 22, 'Heart', 'joel'], ['flac', 'Soulseek', 44.9, 47, 'AlbumHeart', 'oda'], ['opus', 'YouTube', 4.2, 95, 'Import', 'mira'],
  ['flac', 'Lidarr', 36.7, 180, 'Heart', 'joel'], ['flac', 'Soulseek', 25.3, 320, 'Automatic', ''], ['flac', 'Soulseek', 33.8, 700, 'Heart', 'oda'], ['flac', 'Mornye', 29.6, 1500, 'Heart', 'mira']];
const fetched = songs.map((s, i) => {
  const [format, source, mb, minutes, origin, who] = fetchedMeta[i];
  return { ...s, format, source, sizeBytes: mb * 1e6, downloadedAt: ago(minutes), origin, requestedBy: who ? [who] : [], cover: cover(i), path: `/music/${s.artist}/${s.album}/${s.title}.${format}` };
});
const ok = (detail) => ({ ok: true, detail, warning: false, configured: true, state: 'ok', fix: null });
const status = (real) => ({
  ...real,
  octo: ok('Flakyfy is responding'),
  services: { navidrome: ok('Navidrome answers.'), slskd: ok('Logged in and sharing 8,412 songs.'), mornye: ok('Ready.'), lidarr: ok('Lidarr answers.'), ytDlpShim: ok('yt-dlp is ready.'), sonic: ok('Every song has been read.'), lastfm: ok('Last.fm answers.'), catalog: ok('Deezer answers.') },
  downloads: [], crashes: { new: 0 }, version: real.version,
  appAddress: { ...real.appAddress, publicUrl: 'https://music.example.com' },
  setup: { rows: real.setup.rows.map((r) => ({ ...r, state: 'ok', text: { musicServer: 'Navidrome answers.', libraryFolder: 'New songs are saved to /music.', downloadSource: 'Soulseek, then Mornye.', songCheck: 'Connected.', radio: 'Last.fm answers.', notifications: 'Sent to your phone.' }[r.id] || r.text })), summary: { required: 3, done: 3, missing: 0, checking: 0, text: 'Everything is set up.' } },
});

const answers = {
  '/api/admin/browse/session': { signedIn: true, user: 'admin', navidromeSet: true, recovery: false, signInOff: false, install: 'docker' },
  '/api/admin/ambient': { songs: fetched.map((s) => ({ ...s, accent: s.colors[0] })) },
  '/api/admin/downloads': { downloads: fetched },
  '/api/admin/acquisitions': { acquisitions: [
    { id: 'a1', key: 'a1', state: 'downloading', progress: 0.64, title: 'Low Tide', artist: 'Pale Harbour', source: 'Soulseek', requestedBy: ['oda'], startedAt: ago(2), bytesTotal: 32e6 },
    { id: 'a2', key: 'a2', state: 'downloading', progress: 0.22, title: 'Night Service', artist: 'The Late Trams', source: 'Soulseek', requestedBy: ['joel'], startedAt: ago(1), bytesTotal: 41e6 }] },
  '/api/admin/activity': activity,
  '/api/admin/listening': listening,
  '/api/admin/listening/now': { recording: true, serverUtc: ago(0), now: [
    { user: 'mira', songId: 's2', title: 'Slow Orbit', artist: 'Juno Field', client: 'Arpeggi', platform: 'iphone', startedUtc: ago(2) },
    { user: 'joel', songId: 's4', title: 'Glasshouse', artist: 'The Late Trams', client: 'Octo', platform: 'android', startedUtc: ago(1) }] },
};

(async () => {
  const browser = await chromium.launch();
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'shots-'));
  const shoot = async (name, tab, { width = 1440, height = 900, then } = {}) => {
    const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 2, colorScheme: 'dark', reducedMotion: 'reduce', locale: 'en-US', timezoneId: 'UTC' });
    const page = await context.newPage();
    page.on('pageerror', (e) => console.warn(name, 'page error:', e.message));
    await page.route('**/api/**', async (route) => {
      const { pathname, searchParams } = new URL(route.request().url());
      if (route.request().method() !== 'GET') return route.abort();
      if (pathname === '/api/admin/find/cover') return route.fulfill({ contentType: 'image/svg+xml', body: art(+(searchParams.get('id') || 's0').slice(1)) });
      if (answers[pathname]) return route.fulfill({ json: answers[pathname] });
      const real = await route.fetch();
      if (pathname === '/api/admin/status') return route.fulfill({ json: status(await real.json()) });
      return route.fulfill({ response: real });
    });
    await page.goto(`${base}/admin/index.html#${tab}`);
    await page.waitForTimeout(2500);
    // The address is the reader's own: the picture shows a home server's.
    await page.evaluate(() => { const a = document.getElementById('flakyfy-address'); if (a) { a.textContent = 'http://192.168.1.20:5274'; a.hidden = false; document.getElementById('flakyfy-address-words').hidden = true; document.getElementById('copy-flakyfy-address').hidden = false; } });
    await page.evaluate(() => { const c = document.getElementById('activity-cards'); if (c) c.style.display = 'none'; });
    if (then) await then(page);
    await page.waitForTimeout(600);
    const png = path.join(tmp, `${name}.png`);
    await page.screenshot({ path: png });
    execFileSync('python3', ['-c', 'import sys;from PIL import Image;Image.open(sys.argv[1]).convert("RGB").save(sys.argv[2],quality=84,method=6)', png, path.join(out, `${name}.webp`)]);
    await context.close();
  };
  await shoot('status', 'status');
  await shoot('listening', 'listening', { then: (page) => page.locator('.ls-hero').evaluate((el) => window.scrollTo(0, el.getBoundingClientRect().top + window.scrollY - 90)) });
  await shoot('fetched', 'fetched');
  await shoot('phone', 'status', { width: 390, height: 844 });
  await browser.close();
  fs.rmSync(tmp, { recursive: true });
})();
