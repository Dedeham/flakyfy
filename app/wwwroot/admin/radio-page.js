// The Discover Weekly page and the Radio page's source health (radio-page.css). Plain functions
// first, so node can test them; `load()` reads the admin API when either page opens, never before.
(function () {
  'use strict';

  const PILL_WORDS = { unknown: 'not checked', ok: 'ok', degraded: 'trouble', rested: 'resting', off: 'off', unset: 'not set up' };

  // What a source's pill says, from its row of /api/admin/radio/sources: off and not-set-up come
  // before health, since a source that is off is not failing.
  function pillState(source) {
    if (!source.enabled) return 'off';
    if (!source.configured) return 'unset';
    return (source.health && source.health.state) || 'unknown';
  }

  function pillText(source) {
    return PILL_WORDS[pillState(source)] || PILL_WORDS.unknown;
  }

  // The line under a source's name: its last error, or when it last answered, or a blank that
  // keeps the row's height.
  function errorLine(source) {
    const health = source.health || {};
    if (health.lastError) return health.lastError;
    if (health.lastOkUtc) return 'Answered ' + String(health.lastOkUtc).slice(0, 10);
    return ' ';
  }

  function sampleLine(result) {
    if (!result) return ' ';
    if (!result.ok) return 'Failed: ' + (result.error || 'no answer');
    return (result.samples || []).join('; ') || 'It answered with nothing.';
  }

  // One row of the accounts table: what the last build did.
  function accountRow(account) {
    let status = 'Not built yet';
    if (account.lastError) status = 'Failed: ' + account.lastError + (account.songs ? ' (last list kept)' : '');
    else if (account.due) status = 'Rebuild waits for their next visit';
    else if (account.builtUtc) status = 'Built';
    return {
      user: account.user,
      songs: String(account.songs || 0),
      built: account.builtUtc ? String(account.builtUtc).slice(0, 16).replace('T', ' ') : '-',
      status,
    };
  }

  function sourceBreakdown(counts) {
    const names = { deezer: 'Deezer', youtubeMusic: 'YouTube Music', listenBrainz: 'ListenBrainz', lastFm: 'Last.fm' };
    return Object.keys(counts || {}).map((id) => (names[id] || id) + ' ' + counts[id]).join(', ');
  }

  const api = (...args) => (typeof globalThis.api === 'function' ? globalThis.api(...args) : fetch(...args));
  const $ = (id) => document.getElementById(id);

  function renderSources(data) {
    for (const source of data.sources || []) {
      const row = document.querySelector('[data-source="' + source.id + '"]');
      if (!row) continue;
      const pill = row.querySelector('[data-role="pill"]');
      pill.textContent = pillText(source);
      pill.dataset.state = pillState(source);
      row.querySelector('[data-role="err"]').textContent = errorLine(source);
    }
  }

  function renderAccounts(data) {
    const body = $('dw-accounts');
    const select = $('dw-user');
    if (!body || !select) return;
    const chosen = select.value;
    body.textContent = '';
    select.textContent = '';
    for (const account of data.accounts || []) {
      const view = accountRow(account);
      const tr = document.createElement('tr');
      for (const text of [view.user, view.songs, view.built, view.status, sourceBreakdown(account.counts)]) {
        const td = document.createElement('td');
        td.textContent = text;
        tr.appendChild(td);
      }
      body.appendChild(tr);
      const option = document.createElement('option');
      option.value = account.user;
      option.textContent = account.user;
      select.appendChild(option);
    }
    if (!(data.accounts || []).length) {
      const option = document.createElement('option');
      option.value = '';
      option.textContent = 'No accounts yet';
      select.appendChild(option);
    }
    if (chosen) select.value = chosen;
    $('dw-summary').textContent = data.enabled
      ? 'A new list of ' + data.size + ' songs, at most ' + data.maxPerArtist + ' per artist, every ' + data.day + '.'
      : 'Discover Weekly is off.';
  }

  async function read(url) {
    const response = await api(url, { cache: 'no-store' });
    if (!response.ok) throw new Error('The server answered ' + response.status);
    return response.json();
  }

  async function load() {
    try {
      renderAccounts(await read('/api/admin/radio/overview'));
      renderSources(await read('/api/admin/radio/sources'));
    } catch (error) {
      const summary = $('dw-summary');
      if (summary) summary.textContent = 'Could not read Discover Weekly: ' + error.message;
    }
  }

  async function preview() {
    const user = $('dw-user').value;
    const list = $('dw-preview');
    list.textContent = '';
    if (!user) return;
    try {
      const data = await read('/api/admin/radio/discover-weekly?user=' + encodeURIComponent(user));
      for (const song of data.list || []) {
        const li = document.createElement('li');
        const about = [song.year, song.genre].filter(Boolean).join(', ');
        li.textContent = song.artist + ' - ' + song.title + (about ? ' (' + about + ')' : '') + ' (' + song.source + ')';
        list.appendChild(li);
      }
      if (!(data.list || []).length) {
        const li = document.createElement('li');
        li.textContent = 'No list yet.';
        list.appendChild(li);
      }
    } catch (error) {
      list.textContent = error.message;
    }
  }

  async function rebuild() {
    const user = $('dw-user').value;
    if (!user) return;
    const response = await api('/api/admin/radio/discover-weekly/rebuild?user=' + encodeURIComponent(user), { method: 'POST' });
    if (typeof globalThis.toast === 'function') globalThis.toast(response.ok ? 'It will be made the next time they open an app.' : 'Could not ask for a rebuild.', response.ok ? 'ok' : 'error');
    load();
  }

  async function test(id, button) {
    const row = document.querySelector('[data-source="' + id + '"]');
    const out = row.querySelector('[data-role="samples"]');
    button.disabled = true;
    out.textContent = 'Asking...';
    try {
      const response = await api('/api/admin/radio/sources/' + encodeURIComponent(id) + '/test', { method: 'POST' });
      out.textContent = sampleLine(response.ok ? await response.json() : { ok: false, error: 'The server answered ' + response.status });
    } catch (error) {
      out.textContent = sampleLine({ ok: false, error: error.message });
    } finally {
      button.disabled = false;
      load();
    }
  }

  function wire() {
    if (typeof document === 'undefined') return;
    $('dw-preview-btn')?.addEventListener('click', preview);
    $('dw-user')?.addEventListener('change', () => { const list = $('dw-preview'); if (list) list.textContent = ''; });
    $('dw-rebuild-btn')?.addEventListener('click', rebuild);
    for (const button of document.querySelectorAll('[data-test]')) button.addEventListener('click', () => test(button.dataset.test, button));
  }

  const exported = { pillState, pillText, errorLine, sampleLine, accountRow, sourceBreakdown, load };
  if (typeof module !== 'undefined' && module.exports) module.exports = exported;
  if (typeof window !== 'undefined') {
    window.FlakyfyRadioPage = exported;
    if (typeof document !== 'undefined') {
      if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', wire);
      else wire();
    }
  }
})();
