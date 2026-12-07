// The Radio page's Discover Weekly and source words (radio-page.js).
//
//   node --test app/wwwroot/admin/tests/radio_page.test.mjs

import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { test } from 'node:test';

const page = createRequire(import.meta.url)('../radio-page.js');

const source = (over) => ({ id: 'deezer', enabled: true, configured: true, health: { state: 'ok' }, ...over });

test('a source that is off or not set up is not shown as failing', () => {
  assert.equal(page.pillText(source({ enabled: false, health: { state: 'rested' } })), 'off');
  assert.equal(page.pillText(source({ configured: false })), 'not set up');
  assert.equal(page.pillText(source({ health: { state: 'rested' } })), 'resting');
  assert.equal(page.pillText(source({ health: undefined })), 'not checked');
});

test('the error line says the last error, else when it last answered, else keeps its height', () => {
  assert.equal(page.errorLine(source({ health: { state: 'degraded', lastError: 'empty' } })), 'empty');
  assert.equal(page.errorLine(source({ health: { state: 'ok', lastOkUtc: '2026-12-07T10:00:00Z' } })), 'Answered 2026-12-07');
  assert.equal(page.errorLine(source({ health: { state: 'unknown' } })), ' ');
});

test('sample lines name a failure or list what came back', () => {
  assert.equal(page.sampleLine({ ok: false, error: 'No key' }), 'Failed: No key');
  assert.equal(page.sampleLine({ ok: true, samples: ['A - B', 'C - D'] }), 'A - B; C - D');
  assert.equal(page.sampleLine(null), ' ');
});

test('an account row says when a failed build kept the last list or a rebuild waits', () => {
  assert.equal(page.accountRow({ user: 'a', songs: 50, builtUtc: '2026-12-07T06:00:00Z' }).status, 'Built');
  assert.match(page.accountRow({ user: 'a', songs: 50, lastError: 'down' }).status, /last list kept/);
  assert.match(page.accountRow({ user: 'a', songs: 0, due: true }).status, /next visit/);
  assert.equal(page.accountRow({ user: 'a' }).status, 'Not built yet');
  assert.equal(page.sourceBreakdown({ deezer: 30, lastFm: 20 }), 'Deezer 30, Last.fm 20');
});
