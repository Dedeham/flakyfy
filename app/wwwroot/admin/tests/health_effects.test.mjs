// Library health says what each button does beside it: a pill in words, one line, and the
// button described by them; the menu is grouped by what a fix touches; every action's markup
// and handler hook stay as they were.
//
//   node --test app/wwwroot/admin/tests/health_effects.test.mjs

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../admin.js', import.meta.url), 'utf8');
const css = readFileSync(new URL('../admin.css', import.meta.url), 'utf8');
const from = source.indexOf('// ── Library health: what each button does');
const to = source.indexOf('// ── end Library health');
assert.ok(from >= 0 && to > from, 'the block is in the file');
const context = { esc: v => String(v ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c])) };
vm.createContext(context);
vm.runInContext(`${source.slice(from, to)}\nglobalThis.api = { HEALTH_EFFECTS, HEALTH_FIX_ALL_EFFECT, HEALTH_NAV_GROUPS, healthAct, healthEffectText };`, context);
const { HEALTH_EFFECTS, HEALTH_FIX_ALL_EFFECT, HEALTH_NAV_GROUPS, healthAct, healthEffectText } = context.api;

test('a button keeps its own markup and is described by its effect line', () => {
  const html = healthAct('replace', '<button class="btn" type="button" data-version-replace="a1">Replace</button>');
  const id = /aria-describedby="([^"]+)"/.exec(html)?.[1];
  assert.ok(id, html);
  assert.ok(html.includes(`id="${id}"`), 'the description is on the page');
  assert.ok(html.includes('data-version-replace="a1"'));
  assert.match(html, /Downloads/);
  assert.match(html, /Recently removed/);
});

test('every action says in words whether it changes tags, files, downloads or nothing', () => {
  for (const [kind, [tone, pill, note]] of Object.entries(HEALTH_EFFECTS)) {
    assert.ok(['tags', 'files', 'download', 'none'].includes(tone), kind);
    assert.ok(pill && note.endsWith('.'), kind);
  }
  assert.equal(healthAct('nope', '<button>x</button>').includes('health-pill'), false);
  assert.equal(healthAct('retag', ''), '');
  assert.match(healthEffectText('retag', 'n1'), /id="n1"/);
});

test('every fix-all button has an effect and every check is in one menu group', () => {
  for (const effect of Object.values(HEALTH_FIX_ALL_EFFECT)) assert.ok(HEALTH_EFFECTS[effect], effect);
  const grouped = HEALTH_NAV_GROUPS.flatMap(([, names]) => names);
  for (const check of ['duplicates', 'splitAlbums', 'noLength', 'noTrackNumber', 'noAlbumArtist', 'noYear', 'noGenre', 'noCover', 'tags', 'versions']) {
    assert.ok(grouped.includes(check), check);
  }
  assert.equal(new Set(grouped).size, grouped.length);
});

test('the version check keeps its tool wording and puts the technical reason behind Why?', () => {
  assert.match(source, /<details class="health-why"><summary><strong>\$\{esc\(item\.problemLabel\)\}/);
  assert.match(css, /\.health-why > summary:focus-visible/);
  assert.match(css, /\.health-effect \{[^}]*min-height/);
});
