// Runs the Status refresh button's code from admin.js (refreshStatus and recheckStatus) against
// fakes: the button shows it is working while it runs, a failure is said in words beside "Last
// refreshed", and a second press while one runs does nothing.
//
//   node --test app/wwwroot/admin/tests/status_recheck.test.mjs

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../admin.js', import.meta.url), 'utf8');
const start = source.indexOf('async function refreshStatus()');
const end = source.indexOf('// Every card says the same thing when Flakyfy cannot be read');
assert.ok(start > 0 && end > start, 'the refresh code is in admin.js');
const block = source.slice(start, end);

function run({ status, ambient = async () => {} }) {
  const attrs = {};
  const button = {
    disabled: false,
    classList: { add: c => (button.busy = true), remove: c => (button.busy = false) },
    setAttribute: (k, v) => { attrs[k] = v; },
    removeAttribute: k => { delete attrs[k]; },
    focus() {},
  };
  const notes = [];
  const seen = [];
  const ctx = {
    console: { warn() {} },
    document: { getElementById: () => button, activeElement: null },
    statusReadSeq: 0, statusDrawnSeq: 0, rechecking: false,
    statusLastChecked: { textContent: 'not yet' },
    api: async (url, options) => { seen.push({ url, options }); return status(); },
    failure: async (r, fallback) => Object.assign(new Error(fallback), { people: true }),
    failureWords: (error, fallback) => error.message || fallback,
    drawStatus: data => { ctx.drawn = data; },
    drawStatusFailure: words => { ctx.failed = words; },
    loadAmbient: ambient,
    note: (anchor, message, kind) => notes.push([message, kind]),
  };
  vm.createContext(ctx);
  vm.runInContext(`${block};this.refreshStatus = refreshStatus; this.recheckStatus = recheckStatus;`, ctx);
  return { ctx, button, attrs, notes, seen };
}

test('a press rechecks the status and the latest fetched, busy while it runs, and ends quiet', async () => {
  let release;
  const gate = new Promise(r => { release = r; });
  let ambientCalls = 0;
  const t = run({
    status: async () => { await gate; return { ok: true, json: async () => ({ version: '1' }) }; },
    ambient: async () => { ambientCalls += 1; },
  });
  const done = t.ctx.recheckStatus();
  assert.equal(t.button.disabled, true);
  assert.equal(t.attrs['aria-busy'], 'true');
  assert.equal(t.button.busy, true);
  await t.ctx.recheckStatus(); // a second press while one runs does nothing
  assert.equal(t.seen.length, 1);
  release();
  await done;
  assert.equal(t.button.disabled, false);
  assert.equal(t.attrs['aria-busy'], undefined);
  assert.equal(t.attrs['aria-label'], 'Refresh status');
  assert.deepEqual(t.ctx.drawn, { version: '1' });
  assert.equal(ambientCalls, 1);
  assert.deepEqual(t.notes, [['', undefined]]);
  assert.equal(t.seen[0].options.cache, 'no-store');
});

test('a status that cannot be read is said in words beside Last refreshed', async () => {
  const t = run({ status: async () => { throw Object.assign(new Error('x'), { noAnswer: true }); } });
  t.ctx.failureWords = () => 'Flakyfy did not answer.';
  await t.ctx.recheckStatus();
  assert.equal(t.ctx.failed, 'Flakyfy did not answer.');
  assert.deepEqual(t.notes.at(-1), ['Flakyfy did not answer.', 'error']);
  assert.equal(t.button.disabled, false, 'the button is usable again');
});

test('a cancelled read says nothing', async () => {
  const t = run({ status: async () => { throw new Error('aborted'); } });
  t.ctx.failureWords = () => '';
  await t.ctx.recheckStatus();
  assert.deepEqual(t.notes, [['', undefined]]);
});
