// The apps address on Status: which of the five "On this network" cases the page is in, where
// each draws, the hint, "Away from home" with and without an address, and the Lidarr webhook
// line. The block is the part of admin.js from `function normalizeAddress` to the page headers.
//
//   node --test app/wwwroot/admin/tests/app_address.test.mjs

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const admin = readFileSync(new URL('../admin.js', import.meta.url), 'utf8');
const start = admin.indexOf('function normalizeAddress(raw)');
const end = admin.indexOf('// Page headers, the folded sidebar, and hints');
assert.ok(start > 0 && end > start, 'the address block is in admin.js');
const block = admin.slice(start, end);

const IDS = ['flakyfy-address', 'flakyfy-address-words', 'copy-flakyfy-address', 'flakyfy-address-hint', 'lidarr-webhook-address',
  'copy-lidarr-webhook-address', 'flakyfy-public-address-row', 'flakyfy-public-address', 'flakyfy-public-address-words',
  'flakyfy-public-address-set', 'copy-flakyfy-public-address'];

function page({ url, status = null, settings = null }) {
  const here = new URL(url);
  const elements = Object.fromEntries(IDS.map(id => [id, { hidden: false, textContent: '', listeners: {},
    addEventListener(kind, fn) { this.listeners[kind] = fn; }, querySelector: () => null }]));
  const copied = [];
  const context = {
    location: { protocol: here.protocol, hostname: here.hostname, port: here.port, origin: here.origin },
    document: { getElementById: id => elements[id] ?? null },
    navigator: { clipboard: { writeText: async text => { copied.push(text); } } },
    setTimeout: () => 0,
    lastStatus: status,
    currentSettings: settings,
  };
  vm.createContext(context);
  vm.runInContext(block, context);
  return { context, elements, copied };
}

const split = (extra = {}) => ({ appAddress: { split: true, adminPort: 5274, appPort: 4533, appPortGuessed: false, publicUrl: null, ...extra } });

test('before the first status read the address is being found, with no Copy', () => {
  const { elements } = page({ url: 'http://192.168.1.5:5274/admin/' });
  assert.equal(elements['flakyfy-address-words'].textContent, 'Finding the address…');
  assert.equal(elements['flakyfy-address-words'].hidden, false);
  assert.equal(elements['flakyfy-address'].hidden, true);
  assert.equal(elements['copy-flakyfy-address'].hidden, true);
});

test('opened on this machine, any install: the sentence with the port, never a loopback address', () => {
  for (const url of ['http://localhost:5274/admin/', 'http://127.0.0.1:5274/admin/', 'http://127.1.2.3:5274/', 'http://[::1]:5274/']) {
    const one = page({ url, status: { appAddress: null } });
    one.context.renderFlakyfyAddresses();
    assert.equal(one.elements['flakyfy-address-words'].textContent, "Use this server's network address with port 5274.", url);
    assert.equal(one.elements['copy-flakyfy-address'].hidden, true);
    assert.equal(one.elements['flakyfy-address'].hidden, true);
  }
  const two = page({ url: 'http://localhost:5274/admin/', status: split() });
  two.context.renderFlakyfyAddresses();
  assert.equal(two.elements['flakyfy-address-words'].textContent, "Use this server's network address with port 4533.");
});

test('no appAddress, or one port: the address the page was opened on, with Copy', async () => {
  for (const status of [{}, { appAddress: { split: false, adminPort: 5274, appPort: 5274, appPortGuessed: false, publicUrl: null } }]) {
    const one = page({ url: 'http://192.168.1.5:5274/admin/', status });
    one.context.renderFlakyfyAddresses();
    assert.equal(one.elements['flakyfy-address'].textContent, 'http://10.0.0.5:5274');
    assert.equal(one.elements['flakyfy-address'].hidden, false);
    assert.equal(one.elements['flakyfy-address-words'].hidden, true);
    assert.equal(one.elements['copy-flakyfy-address'].hidden, false);
    await one.elements['copy-flakyfy-address'].listeners.click();
    assert.deepEqual(one.copied, ['http://192.168.1.5:5274']);
  }
});

test('a guessed port gives the sentence and a hint that follows the outside address', () => {
  const unset = page({ url: 'http://192.168.1.5:5274/admin/', status: split({ appPortGuessed: true }) });
  unset.context.renderFlakyfyAddresses();
  assert.equal(unset.elements['flakyfy-address-words'].textContent, "Use this server's network address with port 4533.");
  assert.equal(unset.elements['flakyfy-address-hint'].textContent,
    'This is the port Flakyfy listens on. If Docker maps it to a different port, use that one, or set the outside address on Music server.');
  assert.equal(unset.elements['flakyfy-address-hint'].hidden, false);
  assert.equal(unset.elements['copy-flakyfy-address'].hidden, true);
  const set = page({ url: 'http://192.168.1.5:5274/admin/', status: split({ appPortGuessed: true, publicUrl: 'https://music.example.com' }) });
  set.context.renderFlakyfyAddresses();
  assert.equal(set.elements['flakyfy-address-hint'].textContent,
    'This is the port Flakyfy listens on. If Docker maps it to a different port, use that one.');
});

test('split: opened on another port gives the sentence; opened on the admin port gives the app address with Copy', () => {
  const other = page({ url: 'http://192.168.1.5:8080/admin/', status: split() });
  other.context.renderFlakyfyAddresses();
  assert.equal(other.elements['flakyfy-address-words'].textContent, "Use this server's network address with port 4533.");
  assert.equal(other.elements['flakyfy-address-hint'].hidden, true);
  assert.equal(other.elements['copy-flakyfy-address'].hidden, true);
  const same = page({ url: 'http://192.168.1.5:5274/admin/', status: split() });
  same.context.renderFlakyfyAddresses();
  assert.equal(same.elements['flakyfy-address'].textContent, 'http://10.0.0.5:4533');
  assert.equal(same.elements['copy-flakyfy-address'].hidden, false);
  assert.equal(same.elements['flakyfy-address-words'].hidden, true);
  const v6 = page({ url: 'http://[fd00::5]:5274/admin/', status: split() });
  v6.context.renderFlakyfyAddresses();
  assert.equal(v6.elements['flakyfy-address'].textContent, 'http://[fd00::5]:4533', 'the host as the browser gives it, no added brackets');
});

test('Away from home shows the outside address with Copy, or Not set. with the way to set one', async () => {
  const set = page({ url: 'http://192.168.1.5:5274/', status: split({ publicUrl: 'music.example.com' }) });
  set.context.renderFlakyfyAddresses();
  assert.equal(set.elements['flakyfy-public-address'].textContent, 'https://music.example.com');
  assert.equal(set.elements['flakyfy-public-address'].hidden, false);
  assert.equal(set.elements['flakyfy-public-address-words'].hidden, true);
  assert.equal(set.elements['flakyfy-public-address-set'].hidden, true);
  await set.elements['copy-flakyfy-public-address'].listeners.click();
  assert.deepEqual(set.copied, ['https://music.example.com']);

  const none = page({ url: 'http://192.168.1.5:5274/', status: split() });
  none.context.renderFlakyfyAddresses();
  assert.equal(none.elements['flakyfy-public-address-row'].hidden, false, 'the row stays');
  assert.ok(readFileSync(new URL('../index.html', import.meta.url), 'utf8').includes('id="flakyfy-public-address-words" hidden>Not set.</span>'), 'the words are in the page');
  assert.equal(none.elements['flakyfy-public-address-words'].hidden, false);
  assert.equal(none.elements['flakyfy-public-address-set'].hidden, false);
  assert.equal(none.elements['flakyfy-public-address'].hidden, true);
  assert.equal(none.elements['copy-flakyfy-public-address'].hidden, true);

  const older = page({ url: 'http://192.168.1.5:5274/', status: {}, settings: { Server: { PublicUrl: 'https://old.example.com/' } } });
  older.context.renderFlakyfyAddresses();
  assert.equal(older.elements['flakyfy-public-address'].textContent, 'https://old.example.com');
});

test('the Lidarr webhook line follows the apps address and never uses the outside address', () => {
  const url = page({ url: 'http://192.168.1.5:5274/admin/', status: split({ publicUrl: 'https://music.example.com' }) });
  assert.equal(url.context.lidarrWebhookAddress(), 'http://192.168.1.5:4533/api/lidarr/webhook');
  const words = page({ url: 'http://192.168.1.5:8080/admin/', status: split({ publicUrl: 'https://music.example.com' }) });
  assert.equal(words.context.lidarrWebhookAddress(), "Use this server's network address with port 4533, followed by /api/lidarr/webhook.");
  const finding = page({ url: 'http://192.168.1.5:5274/admin/' });
  assert.equal(finding.context.lidarrWebhookAddress(), 'Finding the address…');
  words.context.renderFlakyfyAddresses();
  assert.equal(words.elements['copy-lidarr-webhook-address'].hidden, true);
});

test('the outside-address form is on Music server, not Status', () => {
  const html = readFileSync(new URL('../index.html', import.meta.url), 'utf8');
  const status = html.slice(html.indexOf('data-pane="status"'), html.indexOf('data-pane="fetched"'));
  const musicStart = html.indexOf('data-pane="subsonic"');
  const music = html.slice(musicStart, html.indexOf('<section data-pane="', musicStart));
  assert.ok(!status.includes('id="f-public-url"'));
  assert.ok(music.includes('id="f-public-url"') && music.includes('data-spot="public-address"'));
  assert.ok(status.includes('data-open-tab="subsonic/public-address"'));
});
