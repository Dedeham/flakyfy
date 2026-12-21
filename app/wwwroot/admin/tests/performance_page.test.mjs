// The Performance & problems page's words and rows (performance-page.js).
//
//   node --test app/wwwroot/admin/tests/performance_page.test.mjs

import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { test } from 'node:test';

const page = createRequire(import.meta.url)('../performance-page.js');
const call = { name: 'stream', requests: 1200, failed: 0, givenUp: 2, medianMs: 12.4, p95Ms: 999, slowestMs: 2340 };
const data = {
  since: '2026-12-21T00:00:00Z', stalls: 0, worstStallMs: 0, calls: [{ ...call, name: 'getgenres' }, call],
  downloads: [{ source: 'Soulseek', done: 2, failed: 1, medianMs: 90000, slowestMs: null }], failedDownloads: [], jobs: [],
};

test('what matters most comes first, asked for or not, then the rest', () => {
  const rows = page.rows(data);
  assert.deepEqual(rows[0], ['Play a song', '1,200', '0', '2', '12 ms', '999 ms', '2.3 s']);
  assert.deepEqual(rows[1], ['Covers', '0', '0', '0', '-', '-', '-']);
  assert.equal(rows.at(-1)[0], 'getgenres');
});

test('a download source shows minutes, and a dash where there is no time', () => {
  assert.deepEqual(page.downloadRows(data), [['Soulseek', '2', '1', '1.5 min', '-']]);
});

test('a healthy server has no problems', () => {
  const status = { services: { navidrome: { ok: true } }, crashes: { new: 0 }, memory: { processRssBytes: 104857600 } };
  assert.deepEqual(page.problems(data, status), []);
  assert.equal(page.serverLine(data, status), 'Nothing was held up. Memory in use: 100 MB.');
});

test('every kind of problem is listed, and one without a status read still is', () => {
  const bad = {
    ...data,
    stalls: 1,
    worstStallMs: 1500,
    calls: [{ ...call, failed: 3 }],
    jobs: [{ name: 'AcquisitionWorker', failures: 2, running: true }],
    failedDownloads: [{ artist: 'A', title: 'B', error: 'No source had it.' }],
  };
  const status = { services: { slskd: { ok: false, detail: 'Refused.' } }, crashes: { new: 1 } };
  assert.deepEqual(page.problems(bad, status).map((p) => p.text), [
    'Soulseek: Refused.',
    '1 new crash report.',
    'Background job AcquisitionWorker failed 2 times. It runs again now.',
    'Play a song: 3 of 1,200 requests failed.',
    'The server was held up 1 time, for up to 1.5 s.',
    'Download failed: A - B. No source had it.',
  ]);
  assert.equal(page.problems(bad, undefined).length, 4);
});
