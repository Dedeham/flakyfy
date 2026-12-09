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

  const api = (...args) => (typeof globalThis.api === 'function' ? globalThis.api(...args) : fetch(...args));
  const $ = (id) => document.getElementById(id);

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

  const exported = { wrongRate, rowCells, sourceRows, summaryLine, load };
  if (typeof module !== 'undefined' && module.exports) module.exports = exported;
  if (typeof window !== 'undefined') {
    window.FlakyfyAccuracyPage = exported;
    if (typeof document !== 'undefined') {
      if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', wire);
      else wire();
    }
  }
})();
