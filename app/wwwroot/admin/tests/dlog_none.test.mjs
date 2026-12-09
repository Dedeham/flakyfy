// A download whose log is gone says why, in plain words.
//   node --test app/wwwroot/admin/tests/dlog_none.test.mjs

import assert from 'node:assert/strict';
import { test } from 'node:test';
import vm from 'node:vm';
import { adminSource, sliceBetween } from './lib/views_world.mjs';

const code = sliceBetween(adminSource, 'const DLOG_NONE =', '// What a log answer draws');
const context = vm.createContext({});
vm.runInContext(`${code}\nthis.dlogNone = dlogNone;`, context);

test('each reason for a missing log has its own words and an unknown one keeps the plain message', () => {
  const words = ['before', 'forgotten', 'room'].map(why => context.dlogNone(why));
  assert.equal(new Set(words).size, 3);
  assert.match(words[0], /before Flakyfy kept logs/);
  assert.match(words[1], /older than the list/);
  assert.match(words[2], /make room/);
  assert.equal(context.dlogNone('unknown'), 'Flakyfy did not keep a log for this download.');
  assert.equal(context.dlogNone(undefined), 'Flakyfy did not keep a log for this download.');
});
