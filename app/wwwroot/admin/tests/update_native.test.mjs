// Runs the dashboard's update card (`renderUpdate` in admin.js) against `/api/admin/update`
// answers from a Docker install and from a native one (Flakyfy run from a release's Linux files).
//
//   node --test app/wwwroot/admin/tests/update_native.test.mjs

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../admin.js', import.meta.url), 'utf8');

function block(from, to) {
  const start = source.indexOf(from);
  const end = source.indexOf(to, start);
  assert.ok(start > 0 && end > start, `${from} is in admin.js`);
  return source.slice(start, end);
}

const escape = block('function escapeHtml(s)', '\n}\n') + '\n}\n';
const globals = block('let updateInfo = null;', '// Release notes are Markdown');
const helpers = block('function updateRunActive(', '// Opens About');
const card = block('// A long path breaks once', 'async function loadUpdate(');
// The Errors block: renderUpdate words a failed check through its serverWords.
const errors = block('// ── Errors\n', '// ── end Errors\n');

const IDS = [
  'update-line', 'update-now', 'update-helper-old', 'update-helper-old-where', 'update-reinstall-command',
  'update-notes', 'update-check', 'update-steps', 'update-log', 'update-manual', 'update-manual-where',
  'update-native-steps', 'update-native-all', 'update-command-row', 'update-command', 'update-image-line',
  'update-helper-hint', 'update-native-fine', 'update-image-command', 'update-banner', 'update-banner-text',
  'update-banner-go', 'update-helper-foreign', 'update-helper-foreign-where', 'update-reinstall-command-foreign',
];

// The words of some markup, tags dropped and entities read back.
const text = html => html.replace(/<[^>]*>/g, '').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');

function element() {
  const classes = new Set();
  return {
    hidden: false,
    disabled: false,
    innerHTML: '',
    textContent: '',
    classList: { add: c => classes.add(c), remove: c => classes.delete(c), contains: c => classes.has(c) },
  };
}

const COMMAND = [
  'cd "$(mktemp -d)" &&',
  'base=https://github.com/Dedeham/flakyfy/releases/download/2026.11.20 &&',
  'curl -fLO "$base/flakyfy-2026.11.20-linux-amd64.tar.gz" &&',
  'curl -fLO "$base/flakyfy-yt-dlp-shim-2026.11.20.tar.gz" &&',
  'curl -fLO "$base/SHA256SUMS" &&',
  'sha256sum -c --ignore-missing SHA256SUMS &&',
  'tar -xzf flakyfy-2026.11.20-linux-amd64.tar.gz &&',
  'tar -xzf flakyfy-yt-dlp-shim-2026.11.20.tar.gz &&',
  'rm -rf /opt/flakyfy.previous &&',
  'mv /opt/flakyfy /opt/flakyfy.previous &&',
  'mv flakyfy-2026.11.20-linux-amd64 /opt/flakyfy &&',
  'cp flakyfy-yt-dlp-shim-2026.11.20/*.py /opt/flakyfy-yt-dlp-shim/ &&',
  'cp flakyfy-yt-dlp-shim-2026.11.20/requirements.txt /opt/flakyfy-yt-dlp-shim/ &&',
  'cd /opt/flakyfy-yt-dlp-shim &&',
  'venv/bin/pip install -r requirements.txt &&',
  'systemctl restart flakyfy-yt-dlp-shim flakyfy',
].join('\n');

// The answer as update.rs writes it, a newer release out and no helper on the host.
function answer(extra = {}) {
  return {
    enabled: true,
    repo: 'Dedeham/flakyfy',
    running: '2026.11.16',
    latest: { tag: '2026.11.20', name: '2026.11.20', notes: '', url: 'https://github.com/Dedeham/flakyfy/releases/tag/2026.11.20' },
    newer: [{ tag: '2026.11.20' }],
    updateAvailable: true,
    standing: 'behind',
    checkedUtc: null,
    error: null,
    helper: { installed: false },
    reinstallCommand: 'scripts/updater/install-updater.sh',
    pending: false,
    pendingId: null,
    unanswered: null,
    run: null,
    command: 'git fetch --tags && git checkout --detach 2026.11.20 && (docker compose pull octo yt-dlp-shim flakyfy-sonic || docker compose --profile source build octo-source yt-dlp-shim-source flakyfy-sonic-source) && docker compose up -d',
    imageCommand: 'docker compose pull octo yt-dlp-shim flakyfy-sonic && docker compose up -d octo yt-dlp-shim flakyfy-sonic',
    install: 'docker',
    ...extra,
  };
}

const NATIVE = {
  dir: '/opt/flakyfy',
  arch: 'amd64',
  cpu: 'x86_64',
  shimDir: '/opt/flakyfy-yt-dlp-shim',
  keeps: '/var/lib/flakyfy',
  files: ['flakyfy-2026.11.20-linux-amd64.tar.gz', 'flakyfy-yt-dlp-shim-2026.11.20.tar.gz', 'SHA256SUMS'],
  download: 'https://github.com/Dedeham/flakyfy/releases/download/2026.11.20/',
  command: COMMAND,
};

function render(info, before) {
  const byId = Object.fromEntries(IDS.map(id => [id, element()]));
  const context = {
    console: { warn() {} },
    document: { getElementById: id => byId[id] ?? null, querySelector: () => null },
    localStorage: { getItem: () => null },
    relTime: () => 'just now',
    requestAnimationFrame: () => 0,
  };
  vm.createContext(context);
  vm.runInContext(errors + escape + globals + helpers + card, context);
  // A page that showed the other variant first, so nothing it set is left behind.
  if (before) vm.runInContext(`updateInfo = ${JSON.stringify(before)}; renderUpdate();`, context);
  vm.runInContext(`updateInfo = ${JSON.stringify(info)}; renderUpdate();`, context);
  return byId;
}

test('a Docker install sees the docker compose commands, as before', () => {
  const el = render(answer(), answer({ install: 'native', native: NATIVE }));
  assert.equal(el['update-line'].textContent, 'Flakyfy 2026.11.20 is out.');
  assert.equal(el['update-manual'].hidden, false);
  assert.equal(el['update-manual-where'].textContent, 'To update, run this in your Flakyfy folder:');
  assert.match(text(el['update-command'].innerHTML), /^git fetch --tags && git checkout --detach 2026\.11\.20 && \(docker compose pull/);
  assert.equal(el['update-command'].classList.contains('is-script'), false);
  assert.equal(el['update-command-row'].hidden, false);
  assert.equal(el['update-image-line'].hidden, false);
  assert.equal(text(el['update-image-command'].innerHTML), answer().imageCommand);
  assert.equal(el['update-helper-hint'].hidden, false);
  assert.equal(el['update-native-steps'].hidden, true);
  assert.equal(el['update-native-all'].hidden, true);
  assert.equal(el['update-native-fine'].hidden, true);
  assert.equal(el['update-banner-go'].textContent, 'How to update');
});

test('a native install sees the five native steps and their command, never docker compose', () => {
  const el = render(answer({ install: 'native', native: NATIVE }), answer());
  // The version facts are the same as for Docker.
  assert.equal(el['update-line'].textContent, 'Flakyfy 2026.11.20 is out.');
  assert.equal(el['update-manual'].hidden, false);
  assert.equal(
    text(el['update-manual-where'].innerHTML),
    'This Flakyfy runs without Docker, from /opt/flakyfy. To update it to 2026.11.20, as root on this server:',
  );
  const steps = el['update-native-steps'];
  assert.equal(steps.hidden, false);
  const items = steps.innerHTML.match(/<li>.*?<\/li>/g);
  assert.equal(items.length, 5);
  assert.equal(text(items[0]), 'From the release, download flakyfy-2026.11.20-linux-amd64.tar.gz (Flakyfy for this x86-64 server), flakyfy-yt-dlp-shim-2026.11.20.tar.gz and SHA256SUMS.');
  assert.match(items[0], /^<li>From <a href="https:\/\/github\.com\/Dedeham\/flakyfy\/releases\/tag\/2026\.11\.20"/);
  assert.match(text(items[1]), /Check them: sha256sum -c --ignore-missing SHA256SUMS/);
  assert.match(text(items[2]), /Replace \/opt\/flakyfy with the new Flakyfy folder \(the old one stays as \/opt\/flakyfy\.previous\)/);
  assert.equal(text(items[3]), "Add Flakyfy's memory setting, so memory it frees goes back to the system: the small systemd file /etc/systemd/system/flakyfy.service.d/memory.conf, then systemctl daemon-reload.");
  assert.match(text(items[4]), /Restart both: systemctl restart flakyfy-yt-dlp-shim flakyfy/);
  // The memory path breaks once, right after system/, so neither part is a stub.
  assert.match(items[3], /<code><span class="nobr">\/etc\/systemd\/system\/<\/span><wbr><span class="nobr">flakyfy\.service\.d\/memory\.conf<\/span><\/code>/);
  assert.equal(items[3].match(/<wbr>/g).length, 1);
  assert.equal(el['update-native-all'].hidden, false);
  assert.equal(el['update-command-row'].hidden, false);
  assert.equal(el['update-command'].textContent, COMMAND);
  assert.equal(el['update-command'].classList.contains('is-script'), true);
  assert.doesNotMatch(el['update-command'].textContent, /docker/);
  assert.equal(el['update-image-line'].hidden, true);
  assert.equal(el['update-helper-hint'].hidden, true);
  assert.equal(el['update-native-fine'].hidden, false);
  assert.match(text(el['update-native-fine'].innerHTML), /^Settings and everything Flakyfy keeps in \/var\/lib\/flakyfy stay as they are\./);
  assert.equal(el['update-now'].hidden, true);
  assert.equal(el['update-banner-go'].textContent, 'How to update');
});

test('a native install with a helper file on its host is still never offered Update now', () => {
  const el = render(answer({ install: 'native', native: NATIVE, helper: { installed: true, version: '2', mode: 'git', outdated: false } }));
  assert.equal(el['update-now'].hidden, true);
  assert.equal(el['update-helper-old'].hidden, true);
  assert.equal(el['update-manual'].hidden, false);
  assert.equal(el['update-banner-go'].textContent, 'How to update');
});

test('a native install on a CPU with no release build says so and shows no command', () => {
  const native = { ...NATIVE, arch: null, cpu: 'riscv64', files: [], download: null, command: null };
  const el = render(answer({ install: 'native', native }));
  assert.equal(
    text(el['update-manual-where'].innerHTML),
    'This Flakyfy runs without Docker, from /opt/flakyfy. Releases carry no build for its CPU (riscv64), so update it the way you built it.',
  );
  assert.equal(el['update-native-steps'].hidden, true);
  assert.equal(el['update-native-all'].hidden, true);
  assert.equal(el['update-command-row'].hidden, true);
  assert.equal(el['update-native-fine'].hidden, true);
});

test('with automatic checks off, Check for updates stays on the card and says it looks once', () => {
  const el = render(answer({ enabled: false, updateAvailable: false, askedByHand: false }));
  assert.equal(el['update-check'].hidden, false);
  assert.equal(el['update-check'].disabled, false);
  assert.equal(el['update-line'].textContent, 'Automatic checks are off. Check for updates looks once.');
  assert.equal(el['update-now'].hidden, true);
});
