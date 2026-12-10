// The Listening page's "Listening now": its words, its fixed frame and who may see it.
//
//   node --test app/wwwroot/admin/tests/listening_now.test.mjs

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const admin = readFileSync(new URL('../admin.js', import.meta.url), 'utf8');
const html = readFileSync(new URL('../index.html', import.meta.url), 'utf8');
const css = readFileSync(new URL('../listening.css', import.meta.url), 'utf8');

const start = admin.indexOf('// ── Listening now');
const end = admin.indexOf('// ── end Listening now');
assert.ok(start >= 0 && end > start, 'the block is in the file');
const esc = v => String(v ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const context = { esc, document: { getElementById: () => null, addEventListener() {} } };
vm.createContext(context);
vm.runInContext(admin.slice(start, end).replace(/document\.getElementById\('listening-now-(pause|refresh)'\)[\s\S]*?\n\}\);\n|document\.getElementById\('listening-now-refresh'\)\?[^\n]*\n/g, ''), context);

const NOW = Date.parse('2026-12-09T18:05:00Z');

test('how long ago a play started is said in plain words', () => {
  assert.equal(context.listeningAgo('2026-12-09T18:04:58Z', NOW), 'just now');
  assert.equal(context.listeningAgo('2026-12-09T18:04:15Z', NOW), '45 s ago');
  assert.equal(context.listeningAgo('2026-12-09T18:02:00Z', NOW), '3 min ago');
  assert.equal(context.listeningAgo('2026-12-09T15:00:00Z', NOW), '3 h ago');
  assert.equal(context.listeningAgo('nonsense', NOW), '');
});

test('every empty state is one line in the same frame, in plain words', () => {
  const rows = (data, failed) => context.listeningNowRows(data, NOW, failed);
  assert.match(rows(null, false), /Loading/);
  assert.match(rows(null, true), /Trying again/);
  assert.match(rows({ recording: false, now: [] }, false), /not being recorded.*Record listening/);
  assert.match(rows({ recording: true, now: [] }, false), /Nobody is listening right now/);
  for (const html of [rows(null, false), rows({ recording: true, now: [] }, false)]) {
    assert.equal((html.match(/<li/g) || []).length, 1);
  }
});

test('a play shows the song, the account, the app and its time, and escapes what the apps sent', () => {
  const data = {
    recording: true,
    serverUtc: '2026-12-09T18:05:00Z',
    now: [{ user: 'alex', songId: 's1', title: 'Night<call>', artist: 'Kavinsky', client: 'Octo', platform: 'android', startedUtc: '2026-12-09T18:02:00Z' }],
  };
  const out = context.listeningNowRows(data, NOW, false);
  assert.match(out, /Night&lt;call&gt;/);
  assert.doesNotMatch(out, /Night<call>/);
  assert.match(out, /alex/);
  assert.match(out, /Octo on Android/);
  assert.match(out, /Started 3 min ago/);
  assert.match(out, /width="40" height="40"/);
});

test('the block sits above the page, tells who sees it, and keeps one fixed height', () => {
  assert.ok(html.indexOf('id="listening-now"') < html.indexOf('id="listening-root"'));
  assert.match(html, /Only admins see this/);
  assert.match(html, /id="listening-now-pause"[^>]*aria-pressed="false"/);
  assert.match(css, /\.ls-now-list \{[^}]*height: calc\(var\(--ls-now-row, 56px\) \* 3\)/);
  assert.match(css, /\.ls-now-row \{[^}]*height: 56px/);
});

test('it polls only while the Listening page is shown', () => {
  assert.match(admin, /showListeningNow\(name === 'listening'\)/);
});
