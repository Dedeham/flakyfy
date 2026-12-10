// The Accuracy page: how right each download source was, counted from what people said about
// its files (accuracy-page.css). Plain functions first, so node can test them; `load()` reads the
// admin API when the page opens, never before.
(function () {
  'use strict';

  // The sources always shown, so the table has its rows before the answer arrives.
  const SOURCES = ['Mornye', 'Soulseek', 'YouTube', 'Lidarr'];

  const whole = (n) => Number(n || 0).toLocaleString('en-US');

  // The share of downloads someone called wrong, or a dash when nothing was downloaded.
  function wrongRate(row) {
    const downloads = Number((row && row.downloads) || 0);
    if (!downloads) return '-';
    const wrong = Number(row.wrongSong || 0) + Number(row.wrongVersion || 0);
    return Math.round((wrong / downloads) * 1000) / 10 + '%';
  }

  // One table row of text: the source, then the counts and the rate.
  function rowCells(source, row) {
    const r = row || {};
    return [source, whole(r.downloads), whole(r.wrongSong), whole(r.wrongVersion), whole(r.kept), wrongRate(r)];
  }

  // The sources to show: the usual four in their place, then any other the server counted.
  function sourceRows(data) {
    const by = new Map(((data && data.sources) || []).map((row) => [row.source, row]));
    const names = SOURCES.concat([...by.keys()].filter((name) => !SOURCES.includes(name)));
    return names.map((name) => rowCells(name, by.get(name)));
  }

  function summaryLine(data, account) {
    const total = ((data && data.sources) || []).reduce((sum, row) => sum + Number(row.downloads || 0), 0);
    if (!total) return 'Nothing counted yet. Counting starts with the next download.';
    return whole(total) + (total === 1 ? ' download' : ' downloads') + ' counted' + (account ? ' for ' + account : ' for everyone') + '.';
  }

  // The share among files someone rated (wrong over wrong plus kept), or a dash when none was.
  function ratedRate(row) {
    const r = row || {};
    const wrong = Number(r.wrongSong || 0) + Number(r.wrongVersion || 0);
    const rated = wrong + Number(r.kept || 0);
    if (!rated) return '-';
    return Math.round((wrong / rated) * 1000) / 10 + '%';
  }

  const wrongOf = (r) => Number(r.wrongSong || 0) + Number(r.wrongVersion || 0);

  // By version, newest first: counts, the rate over downloads and the rate over rated files.
  function versionRows(data) {
    return ((data && data.versions) || []).map((r) => [
      r.key, whole(r.downloads), whole(r.wrongSong), whole(r.wrongVersion), whole(r.kept), wrongRate(r), ratedRate(r),
    ]);
  }

  // By week, newest first: the last cell is the bar's width in percent (0 to 100).
  function weekRows(data) {
    return ((data && data.weeks) || []).map((r) => {
      const downloads = Number(r.downloads || 0);
      const pct = downloads ? Math.min(100, Math.round((wrongOf(r) / downloads) * 100)) : 0;
      return [r.key, whole(r.downloads), whole(wrongOf(r)), wrongRate(r), pct];
    });
  }

  // By the check that let the file in.
  function kindRows(data) {
    return ((data && data.kinds) || []).map((r) => [r.key, whole(r.downloads), whole(wrongOf(r)), wrongRate(r)]);
  }

  const OUTCOMES = { wrongSong: 'Wrong song', wrongVersion: 'Wrong version' };

  // The files marked wrong, newest first: title, source, check, version, day, verdict.
  function recentRows(data) {
    return ((data && data.recentWrong) || []).map((r) => [
      r.title || '-', r.source || '-', r.accepted || '-', r.version || '-', String(r.at || '').slice(0, 10) || '-',
      OUTCOMES[r.outcome] || '-',
    ]);
  }

  // How many downloads nobody has rated: a low wrong count means little while this is high.
  function unratedLine(data) {
    const n = Number((data && data.unrated) || 0);
    if (!n) return '';
    return whole(n) + (n === 1 ? ' download is' : ' downloads are') + ' not rated yet, so the wrong rate may be low only because few were checked.';
  }

  const api = (...args) => (typeof globalThis.api === 'function' ? globalThis.api(...args) : fetch(...args));
  const $ = (id) => document.getElementById(id);

  // Fills a table body: every cell titled (clipped text stays readable), a bar for a number cell.
  function fill(id, rows, columns, empty) {
    const body = $(id);
    if (!body) return;
    body.textContent = '';
    if (!rows.length) rows = [[empty]];
    for (const cells of rows) {
      const tr = document.createElement('tr');
      cells.forEach((value, index) => {
        const cell = document.createElement(index === 0 ? 'th' : 'td');
        if (index === 0) cell.scope = 'row';
        if (typeof value === 'number') {
          cell.className = 'acc-bar';
          cell.style.setProperty('--pct', value + '%');
        } else {
          cell.textContent = value;
          cell.title = value;
        }
        if (cells.length === 1) cell.colSpan = columns;
        tr.appendChild(cell);
      });
      body.appendChild(tr);
    }
  }

  function render(data, account) {
    const body = $('acc-rows');
    const select = $('acc-account');
    if (!body || !select) return;
    body.textContent = '';
    for (const cells of sourceRows(data)) {
      const tr = document.createElement('tr');
      cells.forEach((text, index) => {
        const cell = document.createElement(index === 0 ? 'th' : 'td');
        if (index === 0) cell.scope = 'row';
        cell.textContent = text;
        tr.appendChild(cell);
      });
      body.appendChild(tr);
    }
    // Rebuilt only when the accounts changed, so a chosen one stays chosen.
    const names = (data && data.accounts) || [];
    const have = [...select.options].slice(1).map((option) => option.value);
    if (have.join('\n') !== names.join('\n')) {
      select.length = 1;
      for (const name of names) {
        const option = document.createElement('option');
        option.value = name;
        option.textContent = name;
        select.appendChild(option);
      }
    }
    select.value = account || '';
    $('acc-summary').textContent = summaryLine(data, account);
    const unrated = $('acc-unrated');
    if (unrated) unrated.textContent = unratedLine(data);
    fill('acc-versions', versionRows(data), 7, 'Nothing counted yet.');
    fill('acc-weeks', weekRows(data), 5, 'Nothing counted yet.');
    fill('acc-kinds', kindRows(data), 4, 'Nothing counted yet.');
    fill('acc-recent', recentRows(data), 6, 'Nothing marked wrong yet.');
  }

  async function read(account) {
    const url = '/api/admin/accuracy' + (account ? '?account=' + encodeURIComponent(account) : '');
    const response = await api(url, { cache: 'no-store' });
    if (!response.ok) throw new Error('The server answered ' + response.status);
    return response.json();
  }

  async function load() {
    const select = $('acc-account');
    const account = select ? select.value : '';
    try {
      render(await read(account), account);
    } catch (error) {
      const summary = $('acc-summary');
      if (summary) summary.textContent = 'Could not read the counts: ' + error.message;
    }
  }

  function wire() {
    if (typeof document === 'undefined') return;
    $('acc-account')?.addEventListener('change', load);
  }

  const exported = {
    wrongRate, ratedRate, rowCells, sourceRows, summaryLine, versionRows, weekRows, kindRows, recentRows, unratedLine, load,
  };
  if (typeof module !== 'undefined' && module.exports) module.exports = exported;
  if (typeof window !== 'undefined') {
    window.FlakyfyAccuracyPage = exported;
    if (typeof document !== 'undefined') {
      if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', wire);
      else wire();
    }
  }
})();
