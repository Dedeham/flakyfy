// The look's few hard rules, read from the stylesheets: the accent is the logo's own color, no
// decorative gradients, no capitals for labels, nothing smaller than 12px, and no custom property that
// nobody defines (one of those drops its whole declaration without a word).
// admin.css is left out: it is frozen, and family.css overrides it where the two differ.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8').replace(/\r\n/g, '\n');
const bare = (css) => css.replace(/\/\*[\s\S]*?\*\//g, '');
const html = read('../index.html');
const sheets = [...html.matchAll(/<link rel="stylesheet" href="\/admin\/([\w.-]+\.css)"/g)].map((m) => m[1]);
const dashboard = Object.fromEntries(sheets.map((name) => [name, bare(read(`../${name}`))]));
const family = bare(read('../../family/family.css'));
const checked = { ...dashboard, 'family.css': family };

test('the dashboard loads its stylesheets from index.html', () => {
  assert.ok(sheets.includes('dash.css') && sheets.includes('listening.css'), sheets.join(', '));
});

test('the accent and the wave on Status are the logo\'s', () => {
  const logo = read('../../../Assets/flakyfy_logo.svg');
  const color = /stroke="(#[0-9a-f]{6})"/i.exec(logo)[1];
  const brand = /--brand: (#[0-9a-f]{6});/i.exec(dashboard['dash.css'])[1];
  assert.equal(brand.toLowerCase(), color.toLowerCase());
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16));
  assert.ok(family.includes(`--accent-rgb: ${r} ${g} ${b};`), 'the family pages start from the same accent');
  const wave = /--spot-wave: url\("[^"]*<path d='([^']+)'/.exec(dashboard['dash.css'])[1];
  const points = (d) => d.match(/-?\d+(\.\d+)?/g).map((n) => Math.round(Number(n)));
  assert.deepEqual(points(wave), points(/<path d="([^"]+)"/.exec(logo)[1]));
});

test('a gradient only fades, fills or shimmers: never from one color to another', () => {
  for (const [name, css] of Object.entries(checked)) {
    assert.doesNotMatch(css, /(radial|conic)-gradient\(/, name);
    for (const [line] of css.matchAll(/^.*linear-gradient\(.*$/gm)) {
      assert.match(line, /mask-image|transparent/, `${name}: ${line.trim().slice(0, 100)}`);
    }
  }
});

test('labels are in sentence case and at least 12px', () => {
  for (const [name, css] of Object.entries(checked)) {
    assert.doesNotMatch(css, /text-transform:\s*uppercase/, name);
    const small = [...css.matchAll(/font-size:\s*([\d.]+)px/g)].map((m) => Number(m[1])).filter((n) => n > 0 && n < 12);
    assert.deepEqual(small, [], name);
  }
});

test('every custom property the dashboard reads without a fallback is defined', () => {
  const scripts = ['admin.js', 'listening.js', 'crashes.js', 'accuracy-page.js', 'radio-page.js'].map((f) => read(`../${f}`)).join('\n') + html;
  const css = Object.values(dashboard).join('\n');
  const defined = new Set([
    ...[...css.matchAll(/(--[\w-]+)\s*:/g)].map((m) => m[1]),
    ...[...scripts.matchAll(/setProperty\(['"`](--[\w-]+)/g)].map((m) => m[1]),
    ...[...scripts.matchAll(/style="[^"]*?(--[\w-]+):/g)].map((m) => m[1]),
  ]);
  const missing = [...css.matchAll(/var\((--[\w-]+)\s*\)/g)].map((m) => m[1]).filter((name) => !defined.has(name));
  assert.deepEqual([...new Set(missing)], []);
});

test('a skip link comes first and leads to the page', () => {
  assert.match(html, /<body>\s*<button type="button" class="skip-link" id="skip-link">/);
  assert.match(html, /<main class="content" id="content" tabindex="-1">/);
  assert.match(dashboard['dash.css'], /\.skip-link:focus \{ transform: none; \}/);
  assert.match(family, /\.skip-link:focus \{ transform: none; \}/);
});
