// Who's next on the Mixes page (the Who's next block of admin.js, drawn with the Family block's
// familyEl): who is being made, who waits in turn order, who comes after, and when it reads again.
//
//   node --test app/wwwroot/admin/tests/mixes_queue.test.mjs

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';
import { parseHtml } from './lib/mini_dom.mjs';

const source = readFileSync(new URL('../admin.js', import.meta.url), 'utf8').replace(/\r\n/g, '\n');
const html = readFileSync(new URL('../index.html', import.meta.url), 'utf8').replace(/\r\n/g, '\n');

function block(name) {
  const start = source.indexOf(`// ── ${name}\n`);
  const end = source.indexOf(`// ── end ${name}`, start);
  assert.ok(start >= 0 && end > start, `the ${name} block exists`);
  return source.slice(start, end);
}
function functionSource(name) {
  const start = source.indexOf(`function ${name}(`);
  assert.ok(start >= 0, `${name} is in admin.js`);
  return source.slice(start, source.indexOf('\n}\n', start) + 3);
}

const reply = (status, body) => ({ ok: status < 400, status, json: async () => body });
const settle = () => new Promise(resolve => setImmediate(resolve));
const EMPTY = { atOnce: 2, running: [], waiting: [], next: [] };

function world(answer) {
  const doc = parseHtml('<body><div id="mixes-queue" hidden></div></body>');
  const timers = new Map();
  const asked = [];
  const context = vm.createContext({
    console: { warn() {}, log() {} },
    document: doc,
    currentSettings: {},
    gatePromise: null,
    setInterval: (fn, every) => { timers.set(timers.size + 1, { fn, every }); return timers.size; },
    clearInterval: id => { timers.delete(id); },
  });
  vm.runInContext(block('Errors'), context);
  vm.runInContext(block('Family'), context);
  vm.runInContext(functionSource('mornyeWhen'), context);
  vm.runInContext(block("Who's next"), context);
  context.api = async url => { asked.push(url); return answer(); };
  const card = doc.getElementById('mixes-queue');
  const groups = () => [...card.querySelectorAll('.set-group')].map(group => ({
    label: group.querySelector('.set-group-label').textContent,
    rows: [...group.querySelectorAll('.set-row')].map(row => [...row.querySelectorAll('.set-info-t, .set-info-d')].map(node => node.textContent)),
  }));
  return { context, doc, card, groups, timers, asked };
}

test('the card and its setting are on the Mixes page', () => {
  const pane = html.slice(html.indexOf('<section data-pane="mixes">'), html.indexOf('id="charts-section"'));
  assert.ok(pane.includes("<h3 class=\"set-title\">Who's next</h3>"));
  assert.ok(pane.includes("A due list is made the next time that person's app asks for playlists."));
  assert.match(pane, /name="GeneratedPlaylists\.RefreshesAtOnce" type="number" min="1" max="10" data-number="true"/);
  assert.ok(pane.includes('id="mixes-queue" hidden'));
  assert.ok(source.includes("if (typeof showMixesQueue === 'function') showMixesQueue(name === 'mixes');"));
  assert.ok(source.includes("if (form.dataset.section === 'generated-playlists-queue') setTimeout(loadMixesQueue, 700);"));
});

test('who is on, who waits in turn order with the expected time, and who comes next', () => {
  const { context, card, groups } = world();
  const now = new Date(2026, 11, 27, 10, 0);
  const at = (hour, minute, day = 27) => new Date(2026, 11, day, hour, minute).toISOString();
  const when = iso => context.mornyeWhen(iso, now);

  context.renderMixesQueue({
    atOnce: 3,
    running: [{ user: 'anna', startedAt: at(9, 58) }],
    waiting: [
      { user: 'zoe', queuedAt: at(9, 59), expectedAt: at(10, 4) },
      { user: 'ben', queuedAt: at(9, 59), expectedAt: null },
      { user: 'dan', queuedAt: at(9, 59), expectedAt: at(9, 59) },
    ],
    next: [
      { user: 'cleo', dueAt: at(9, 0), updatedAt: at(9, 0, 13) },
      { user: 'eve', dueAt: at(8, 0, 29), updatedAt: at(8, 0, 15) },
    ],
  }, now);

  assert.equal(card.hidden, false);
  const [running, waiting, next] = groups();
  assert.equal(running.label, 'Being made now, up to 3 at once');
  assert.deepEqual(running.rows, [['anna', `Since ${when(at(9, 58))}`]]);
  assert.equal(waiting.label, 'Waiting, in this order');
  const since = `Waiting since ${when(at(9, 59))}`;
  assert.deepEqual(waiting.rows, [
    ['1. zoe', since, `About ${when(at(10, 4))}`],
    ['2. ben', since, 'Time not known yet'],
    ['3. dan', since, 'Any moment'],
  ]);
  assert.deepEqual(next.rows, [
    ['cleo', `Last made ${when(at(9, 0, 13))}`, 'Due, when their app asks'],
    ['eve', `Last made ${when(at(8, 0, 15))}`, `From ${when(at(8, 0, 29))}`],
  ]);
});

test('each empty part says so in plain words', () => {
  const { context, groups } = world();
  context.renderMixesQueue(EMPTY);
  assert.deepEqual(groups().map(group => group.rows), [
    [['No lists are being made right now.']],
    [['Nobody is waiting.']],
    [['Nobody else is due. People show up here once their lists have been made.']],
  ]);
});

test('a name with markup in it is shown as text', () => {
  const { context, card } = world();
  const user = '<img src=x onerror=alert(1)>';
  const time = '2026-12-27T10:00:00Z';
  context.renderMixesQueue({
    atOnce: 2,
    running: [{ user, startedAt: time }],
    waiting: [{ user, queuedAt: time, expectedAt: null }],
    next: [{ user, dueAt: time, updatedAt: time }],
  });
  assert.equal(card.querySelectorAll('img').length, 0);
  assert.equal(card.textContent.split(user).length - 1, 3);
});

test('it reads every few seconds while the page is shown and visible, and stops when left', async () => {
  const { context, doc, timers, asked } = world(() => reply(200, EMPTY));
  doc.visibilityState = 'visible';
  context.showMixesQueue(true);
  await settle();
  assert.deepEqual(asked, ['/api/admin/mixes/queue']);
  const [{ fn, every }] = [...timers.values()];
  assert.ok(every >= 2000 && every <= 10000);

  fn();
  await settle();
  assert.equal(asked.length, 2);
  doc.visibilityState = 'hidden';
  fn();
  await settle();
  assert.equal(asked.length, 2, 'a hidden page asks nothing');

  context.showMixesQueue(false);
  assert.equal(timers.size, 0);
});

test('a refused caller sees no names and is not asked for again; a failed read says so', async () => {
  let answer = reply(200, { ...EMPTY, running: [{ user: 'anna', startedAt: '2026-12-27T10:00:00Z' }] });
  const { context, card, timers } = world(() => answer);
  context.showMixesQueue(true);
  await settle();
  assert.match(card.textContent, /anna/);

  answer = reply(500, null);
  await context.loadMixesQueue();
  assert.equal(card.textContent, "Couldn't read who's next. Trying again.");
  assert.equal(timers.size, 1);

  answer = reply(403, { error: 'Owner and co-admins only.' });
  await context.loadMixesQueue();
  assert.equal(card.hidden, true);
  assert.equal(timers.size, 0);
});
