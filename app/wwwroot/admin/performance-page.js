// The Performance & problems page: what needs a look, and how long requests and downloads take.
// Plain functions first, so node can test them; `load()` reads the admin API when the page opens
// or Refresh is pressed.
(function () {
  'use strict';

  // What people notice in their music app, always shown and in this order.
  const IMPORTANT = [
    ['stream', 'Play a song'],
    ['getcoverart', 'Covers'],
    ['search3', 'Search'],
    ['getalbumlist2', 'Album lists'],
    ['getalbum', 'Open an album'],
    ['getartist', 'Open an artist'],
    ['getplaylists', 'Playlists'],
    ['getplaylist', 'Open a playlist'],
    ['star', 'Heart a song'],
    ['getlyricsbysongid', 'Lyrics'],
  ];
  const SERVICES = {
    navidrome: 'Music server', slskd: 'Soulseek', mornye: 'Mornye', lidarr: 'Lidarr',
    ytDlpShim: 'YouTube downloader', sonic: 'Sound analysis', lastfm: 'Last.fm', catalog: 'Music catalog',
  };

  const whole = (n) => Number(n || 0).toLocaleString('en-US');
  const count = (n, one) => `${whole(n)} ${one}${n === 1 ? '' : 's'}`;
  function time(ms) {
    if (ms === null || ms === undefined) return '-';
    if (ms >= 60000) return (ms / 60000).toFixed(1) + ' min';
    return ms >= 1000 ? (ms / 1000).toFixed(1) + ' s' : Math.round(ms) + ' ms';
  }

  const label = (name) => (IMPORTANT.find(([key]) => key === name) || [name, name])[1];

  function rows(data) {
    const by = new Map(data.calls.map((c) => [c.name, c]));
    const cells = (c) => [
      label(c.name), whole(c.requests), whole(c.failed), whole(c.givenUp), time(c.medianMs), time(c.p95Ms), time(c.slowestMs),
    ];
    const first = IMPORTANT.map(([name, words]) => (by.has(name) ? cells(by.get(name)) : [words, '0', '0', '0', '-', '-', '-']));
    const keys = IMPORTANT.map(([name]) => name);
    return first.concat(data.calls.filter((c) => !keys.includes(c.name)).map(cells));
  }

  const downloadRows = (data) => data.downloads.map((d) => [
    d.source, whole(d.done), whole(d.failed), time(d.medianMs), time(d.slowestMs),
  ]);

  function summaryLine(data) {
    const sum = (key) => data.calls.reduce((total, c) => total + c[key], 0);
    return `Since ${new Date(data.since).toLocaleString()}: ${count(sum('requests'), 'request')}, ${whole(sum('failed'))} failed, ${whole(sum('givenUp'))} given up by the app.`;
  }

  function serverLine(data, status) {
    const held = data.stalls
      ? `Everything was held up ${count(data.stalls, 'time')}, for up to ${time(data.worstStallMs)}.`
      : 'Nothing was held up.';
    const bytes = status?.memory?.processRssBytes;
    return bytes ? `${held} Memory in use: ${whole(Math.round(bytes / 1048576))} MB.` : held;
  }

  // Each problem: its words, and the page that has more (none for what is said here in full).
  function problems(data, status) {
    const found = [];
    for (const [key, service] of Object.entries(status?.services || {})) {
      if (!service.ok) found.push({ text: `${SERVICES[key] || key}: ${service.detail || 'not answering'}`, tab: 'status' });
    }
    const crashes = status?.crashes?.new;
    if (crashes) found.push({ text: `${count(crashes, 'new crash report')}.`, tab: 'crashes' });
    for (const job of data.jobs) {
      found.push({
        text: `Background job ${job.name} failed ${count(job.failures, 'time')}. ${job.running ? 'It runs again now.' : 'It is not running now.'}`,
        tab: 'crashes',
      });
    }
    for (const c of data.calls.filter((call) => call.failed)) {
      found.push({ text: `${label(c.name)}: ${whole(c.failed)} of ${count(c.requests, 'request')} failed.`, tab: 'crashes' });
    }
    if (data.stalls) found.push({ text: `The server was held up ${count(data.stalls, 'time')}, for up to ${time(data.worstStallMs)}.` });
    for (const d of data.failedDownloads) {
      const song = [d.artist, d.title].filter(Boolean).join(' - ') || 'A song';
      found.push({ text: `Download failed: ${song}. ${d.error || ''}`.trim() });
    }
    return found;
  }

  const $ = (id) => document.getElementById(id);

  function fill(id, lines, empty) {
    const body = $(id);
    const columns = body.closest('table').querySelectorAll('thead th').length;
    body.replaceChildren(...(lines.length ? lines : [[empty]]).map((cells) => {
      const tr = document.createElement('tr');
      cells.forEach((text, index) => {
        const cell = document.createElement(index === 0 && lines.length ? 'th' : 'td');
        if (cell.tagName === 'TH') cell.scope = 'row';
        if (!lines.length) cell.colSpan = columns;
        cell.textContent = text;
        tr.appendChild(cell);
      });
      return tr;
    }));
  }

  async function read(path) {
    const response = await fetch(path, { cache: 'no-store' });
    if (!response.ok) throw new Error(String(response.status));
    return response.json();
  }

  async function load() {
    // The status asks every service, so it can be slow or fail; the numbers show without it.
    const [numbers, services] = await Promise.allSettled([read('/api/admin/performance'), read('/api/admin/status')]);
    if (numbers.status === 'rejected') {
      $('perf-state').textContent = 'Could not load this page. Press Refresh to try again.';
      return;
    }
    const data = numbers.value;
    const status = services.value;
    const found = problems(data, status);
    const unread = status ? '' : ' The services could not be checked.';
    $('perf-state').textContent = (found.length ? `${count(found.length, 'problem')} found.` : 'No problems found.') + unread;
    $('perf-problems').replaceChildren(...found.map(({ text, tab }) => {
      const item = document.createElement('li');
      item.textContent = text + ' ';
      if (tab) {
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'link-button';
        button.dataset.openTab = tab;
        button.textContent = tab === 'status' ? 'Open Status' : 'Open Crashes & logs';
        item.appendChild(button);
      }
      return item;
    }));
    $('perf-summary').textContent = summaryLine(data);
    $('perf-server').textContent = serverLine(data, status);
    fill('perf-rows', rows(data), '');
    fill('perf-downloads', downloadRows(data), 'No downloads ended in the last three hours.');
  }

  const exported = { rows, downloadRows, summaryLine, serverLine, problems, load };
  if (typeof module !== 'undefined' && module.exports) module.exports = exported;
  if (typeof window !== 'undefined') {
    window.FlakyfyPerformancePage = exported;
    // The script tag sits after the page, so the button is there.
    $('perf-refresh')?.addEventListener('click', load);
  }
})();
