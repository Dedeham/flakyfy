// Runs the pure logic of "Why songs are in Review" (between `// Why songs are in Review: pure logic`
// and `// End of the why pure logic.` in admin.js): the count chips and the filter.
//
//   node --test app/wwwroot/admin/tests/review_why.test.mjs

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../admin.js', import.meta.url), 'utf8');
const start = source.indexOf('// Why songs are in Review: pure logic');
const end = source.indexOf('// End of the why pure logic.');
assert.ok(start > 0 && end > start, 'the why pure logic is in admin.js');
const context = vm.createContext({});
vm.runInContext(`${source.slice(start, end)}\nthis.api = { whyChips, whyRows, whyBitError };`, context);
const w = context.api;
const plain = value => JSON.parse(JSON.stringify(value));

const body = {
  byCause: { NoEntry: { open: 2, settled: 1 }, BelowThreshold: { open: 1, settled: 0 } },
  bySource: { Soulseek: { open: 3, settled: 1 } },
  byRaisedBy: { download: { open: 4, settled: 0 } },
};
const entries = [
  { cause: 'NoEntry', source: 'Soulseek', raisedBy: 'download', previewBitError: 0.31 },
  { cause: 'BelowThreshold', source: 'unknown', raisedBy: 'sweep' },
];

test('chips list each group biggest first, open and settled together', () => {
  assert.deepEqual(plain(w.whyChips(body)), [
    { group: 'byCause', name: 'NoEntry', count: 3 },
    { group: 'byCause', name: 'BelowThreshold', count: 1 },
    { group: 'bySource', name: 'Soulseek', count: 4 },
    { group: 'byRaisedBy', name: 'download', count: 4 },
  ]);
  assert.deepEqual(plain(w.whyChips(null)), []);
});

test('a chip keeps only its rows, and none keeps all', () => {
  assert.equal(w.whyRows(entries, null).length, 2);
  assert.equal(w.whyRows(entries, { group: 'byCause', name: 'NoEntry' }).length, 1);
  assert.equal(w.whyRows(entries, { group: 'bySource', name: 'nowhere' }).length, 0);
  assert.deepEqual(plain(w.whyRows(undefined, null)), []);
});

test('the bit error reads as a percent, or none when never compared', () => {
  assert.equal(w.whyBitError(entries[0]), '31% of bits differ');
  assert.equal(w.whyBitError(entries[1]), 'none');
});
