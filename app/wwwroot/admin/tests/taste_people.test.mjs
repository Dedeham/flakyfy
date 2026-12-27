// Each person's genre lists on the Mixes page (the Taste people block of admin.js, drawn with the
// Family block's familyEl): the page shows what the server holds, a save sends it back as the PUT
// takes it with the row's revision, and a refused save (409) shows the latest rows.
//
//   node --test app/wwwroot/admin/tests/taste_people.test.mjs

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../admin.js', import.meta.url), 'utf8').replace(/\r\n/g, '\n');
const html = readFileSync(new URL('../index.html', import.meta.url), 'utf8');

function block(name) {
  const start = source.indexOf(`// ── ${name}\n`);
  const end = source.indexOf(`// ── end ${name}`, start);
  assert.ok(start >= 0 && end > start, `the ${name} block exists`);
  return source.slice(start, end);
}

// A page tree small enough to read. A select's value is its selected option's, as in a browser.
class Node {
  constructor(tag) { this.tag = tag; this.attrs = {}; this.children = []; this.className = ''; this.listeners = {}; this.hidden = false; this._value = ''; }
  setAttribute(key, value) { this.attrs[key] = value; if (key === 'value') this._value = value; }
  getAttribute(key) { return this.attrs[key] ?? null; }
  append(...kids) { this.children.push(...kids); }
  replaceChildren(...kids) { this.children = kids; }
  addEventListener(type, fn) { this.listeners[type] = fn; }
  querySelector(tag) { return all(this).find(node => node !== this && node.tag === tag) ?? null; }
  get value() {
    if (this.tag !== 'select') return this._value;
    const options = this.children.filter(kid => kid.tag === 'option');
    return (options.find(option => 'selected' in option.attrs) ?? options[0])?._value ?? '';
  }
  set value(text) {
    if (this.tag !== 'select') { this._value = String(text); return; }
    this.children.forEach(option => { if (option._value === text) option.attrs.selected = ''; else delete option.attrs.selected; });
  }
  get textContent() { return this.children.map(kid => (typeof kid === 'string' ? kid : kid.textContent)).join(''); }
  set textContent(text) { this.children = [String(text)]; }
}
function all(root) {
  const out = [];
  const walk = node => { if (typeof node === 'string') return; out.push(node); node.children.forEach(walk); };
  walk(root);
  return out;
}

const reply = (status, body) => ({ ok: status < 400, status, json: async () => body, clone() { return this; } });

const SERVER = { tasteMixes: true, count: 3, size: 50, refreshDays: 14, newShare: 20, activeHoursPerWeek: 5 };

function person(extra = {}) {
  return {
    user: 'anna',
    role: 'Member',
    revision: 4,
    choices: {},
    detected: [{ key: 'taste:hip-hop@dach', name: 'Deutschrap', share: 41.6, plays: 120 }],
    hoursPerWeek: 6.5,
    profileReady: true,
    ...extra,
  };
}

function world(people, answer) {
  const card = new Node('div');
  const body = new Node('div');
  const puts = [];
  const byId = id => (id === 'taste-people' ? card : id === 'taste-people-body' ? body : all(body).find(node => node.attrs.id === id) ?? null);
  const context = vm.createContext({
    console: { warn() {}, log() {} },
    document: {
      getElementById: byId,
      createElement: tag => new Node(tag),
      querySelectorAll: selector => {
        assert.equal(selector, '#taste-genres [data-taste-key]');
        return all(byId('taste-genres')).filter(node => 'data-taste-key' in node.attrs);
      },
      addEventListener() {},
    },
    CSS: { escape: text => text },
    currentSettings: { GeneratedPlaylists: { TasteCommentFormat: 'Weil du viel {0} hörst' } },
  });
  vm.runInContext(block('Errors'), context);
  vm.runInContext(block('Family'), context);
  vm.runInContext(block('Taste people'), context);
  context.api = async (url, options = {}) => {
    if (options.method === 'PUT') {
      puts.push({ url, body: JSON.parse(options.body) });
      return answer(JSON.parse(options.body));
    }
    return reply(200, { people, server: SERVER, limits: {} });
  };
  return { context, card, body, puts, byId };
}

test('the Mixes page holds the card, and the Family page the form for its settings', () => {
  assert.match(html, /<div class="set-section" id="taste-people" data-spot="taste-people" data-own-save hidden>/);
  assert.match(html, /<form data-section="generated-playlists-taste" class="set-card">/);
  assert.match(html, /<form data-section="family-globals" class="set-card">/);
  for (const key of ['TasteMixes', 'TasteMixCount', 'TasteMixSize', 'TasteRefreshDays', 'TasteNewShare', 'RefreshesAtOnce',
    'TasteMinPlays', 'TasteActiveHoursPerWeek', 'TasteCreateShare', 'TasteMinArtists', 'TasteNames', 'TasteCommentFormat']) {
    assert.match(html, new RegExp(`name="GeneratedPlaylists\\.${key}"`), key);
  }
  for (const gone of ['TasteSource', 'TasteDownloadsPerWeek', 'TasteRemoveShare']) assert.ok(!html.includes(gone), gone);
  for (const key of ['HomeNetworks', 'InviteDays', 'OwnerSeesMemberLibraries', 'OwnerSeesMemberPlaylists', 'UnmanagedAccounts',
    'KidUnratedIsExplicit', 'FastPullFactor', 'RadioStreamsPerPerson', 'ManageFromAway']) {
    assert.match(html, new RegExp(`name="Family\\.${key}"`), key);
  }
});

test("an untouched page saves the person's choices as they are, with the row's revision", async () => {
  const anna = person({
    choices: { count: 5, discoverWeekly: false, newShare: 0, pinned: ['taste:pop'], names: { 'taste:hip-hop@dach': 'Rap' }, comment: 'Für {0}' },
  });
  const { context, card, body, puts } = world([anna], sent => reply(200, { people: [{ ...anna, revision: 5 }], server: SERVER }));

  await context.loadTastePeople();

  assert.equal(card.hidden, false);
  assert.match(body.textContent, /Deutschrap/);
  assert.match(body.textContent, /42 % of their listening, 120 plays/);
  assert.match(body.textContent, /About 6\.5 hours a week/);
  await context.saveTastePerson();
  assert.equal(puts.length, 1);
  assert.equal(puts[0].url, '/api/admin/taste/listeners/anna');
  assert.deepEqual(puts[0].body, {
    revision: 4,
    tasteMixes: null,
    discoverWeekly: false,
    autoDownloads: null,
    newShare: 0,
    count: 5,
    size: null,
    refreshDays: null,
    pinned: ['taste:pop'],
    blocked: [],
    names: { 'taste:hip-hop@dach': 'Rap' },
    comment: 'Für {0}',
  });
  assert.match(body.textContent, /Saved\./);
});

test('a save refused as stale shows the latest row and says so', async () => {
  const anna = person();
  const latest = person({ revision: 9, choices: { count: 2 } });
  const { context, body, byId } = world([anna], () => reply(409, { error: 'Changed elsewhere just now; showing the latest.', people: [latest], server: SERVER }));
  await context.loadTastePeople();
  byId('taste-p-count').value = '7';

  await context.saveTastePerson();

  assert.equal(byId('taste-p-count').value, '2');
  assert.match(body.textContent, /Changed elsewhere just now\. The latest is shown; make your change again\./);
});

test('a caller the server refuses gets no card', async () => {
  const { context, card } = world([], () => reply(200, {}));
  context.api = async () => reply(403, { error: 'Sign in with your Navidrome admin account to see each person\'s genres.' });
  card.hidden = true;

  await context.loadTastePeople();

  assert.equal(card.hidden, true);
});

test('a caller who may not see listening gets the choices without what the person plays, and still saves', async () => {
  const anna = person({ detected: [], hoursPerWeek: null, profileReady: null, profileHidden: true, choices: { pinned: ['taste:pop'] } });
  const { context, body, puts } = world([anna], () => reply(200, { people: [{ ...anna, revision: 5 }], server: SERVER }));

  await context.loadTastePeople();

  assert.match(body.textContent, /Sign in to the dashboard to see what each person listens to\./);
  assert.doesNotMatch(body.textContent, /of their listening,|About [\d.]+ hours a week|Enough plays/);
  assert.match(body.textContent, /pop: not in their listening now/);
  await context.saveTastePerson();
  assert.equal(puts.length, 1);
  assert.deepEqual(puts[0].body.pinned, ['taste:pop']);
});

test('a typed genre is sent as Always, a found one set to Never with its own name, and typed numbers as numbers', async () => {
  const anna = person();
  const { context, body, puts, byId } = world([anna], () => reply(200, { people: [{ ...anna, revision: 5 }], server: SERVER }));
  await context.loadTastePeople();

  byId('taste-add').value = ' Pop ';
  all(body).find(node => node.tag === 'button' && node.textContent === 'Add genre').listeners.click();
  const found = all(body).find(node => node.attrs['data-taste-key'] === 'taste:hip-hop@dach');
  found.querySelector('select').value = 'block';
  found.querySelector('input').value = ' Rap aus DE ';
  byId('taste-p-size').value = '80';
  byId('taste-p-dw').value = 'false';
  await context.saveTastePerson();

  const sent = puts[0].body;
  assert.deepEqual(sent.pinned, ['taste:pop']);
  assert.deepEqual(sent.blocked, ['taste:hip-hop@dach']);
  assert.deepEqual(sent.names, { 'taste:hip-hop@dach': 'Rap aus DE' });
  assert.equal(sent.size, 80);
  assert.equal(sent.count, null);
  assert.equal(sent.discoverWeekly, false);
});

test("a save the server refuses shows the server's words", async () => {
  const { context, body } = world([person()], () => reply(400, { error: 'Lists: 1 to 10.' }));
  await context.loadTastePeople();

  await context.saveTastePerson();

  assert.match(body.textContent, /Lists: 1 to 10\./);
  assert.doesNotMatch(body.textContent, /Saved\./);
});

test('the share of new songs shows the server value while empty, and is sent as a number', async () => {
  const anna = person();
  const { context, body, puts, byId } = world([anna], () => reply(200, { people: [{ ...anna, revision: 5 }], server: SERVER }));
  await context.loadTastePeople();

  const share = byId('taste-p-new');
  assert.equal(share.value, '');
  assert.equal(share.attrs.placeholder, '20');
  assert.equal(share.attrs.max, '100');
  assert.match(body.textContent, /join the library only by a heart, a playlist or enough plays/);
  share.value = '35';
  await context.saveTastePerson();

  assert.equal(puts[0].body.newShare, 35);
  assert.ok(!('source' in puts[0].body) && !('downloadsPerWeek' in puts[0].body));
});

test('a save the server could not write shows its error and keeps the edits for another try', async () => {
  const anna = person({ choices: { count: 2 } });
  let answer = () => reply(500, { error: 'The choices could not be saved.' });
  const { context, body, puts, byId } = world([anna], sent => answer(sent));
  await context.loadTastePeople();
  byId('taste-p-count').value = '7';
  byId('taste-p-new').value = '40';

  await context.saveTastePerson();

  assert.match(body.textContent, /The choices could not be saved\./);
  assert.doesNotMatch(body.textContent, /Saved\./);
  assert.equal(byId('taste-p-count').value, '7');
  assert.equal(byId('taste-p-new').value, '40');

  answer = () => reply(200, { people: [{ ...anna, revision: 5 }], server: SERVER });
  await context.saveTastePerson();
  assert.deepEqual([puts[1].body.count, puts[1].body.newShare, puts[1].body.revision], [7, 40, 4]);
  assert.match(body.textContent, /Saved\./);
});
