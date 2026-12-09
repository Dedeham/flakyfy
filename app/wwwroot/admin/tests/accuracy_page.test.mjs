// The Accuracy page's words and rows (accuracy-page.js).
//
//   node --test app/wwwroot/admin/tests/accuracy_page.test.mjs

import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { test } from 'node:test';

const page = createRequire(import.meta.url)('../accuracy-page.js');

test('the wrong rate counts wrong songs and wrong versions over downloads', () => {
  assert.equal(page.wrongRate({ downloads: 8, wrongSong: 1, wrongVersion: 1 }), '25%');
  assert.equal(page.wrongRate({ downloads: 3, wrongSong: 1 }), '33.3%');
  assert.equal(page.wrongRate({ downloads: 5, kept: 5 }), '0%');
});

test('a source with no downloads shows a dash, never a divide by nothing', () => {
  assert.equal(page.wrongRate({ downloads: 0, wrongSong: 2 }), '-');
  assert.equal(page.wrongRate(undefined), '-');
});

test('the four usual sources are always rows, in order, even before any count', () => {
  const rows = page.sourceRows({ sources: [] });
  assert.deepEqual(rows.map((row) => row[0]), ['Mornye', 'Soulseek', 'YouTube', 'Lidarr']);
  assert.deepEqual(rows[0], ['Mornye', '0', '0', '0', '0', '-']);
});

test('counts fill their source row and an unknown source is added after the usual four', () => {
  const rows = page.sourceRows({ sources: [
    { source: 'Soulseek', downloads: 1200, wrongSong: 6, wrongVersion: 6, kept: 40 },
    { source: 'Elsewhere', downloads: 2, wrongSong: 0, wrongVersion: 0, kept: 0 },
  ] });
  assert.deepEqual(rows[1], ['Soulseek', '1,200', '6', '6', '40', '1%']);
  assert.equal(rows.length, 5);
  assert.equal(rows[4][0], 'Elsewhere');
});

test('the summary says nothing is counted yet, or how many and for whom', () => {
  assert.match(page.summaryLine({ sources: [] }, ''), /Nothing counted yet/);
  assert.equal(page.summaryLine({ sources: [{ source: 'Mornye', downloads: 1 }] }, ''), '1 download counted for everyone.');
  assert.equal(page.summaryLine({ sources: [{ source: 'Mornye', downloads: 4 }] }, 'ann'), '4 downloads counted for ann.');
});
