import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const code = readFileSync(new URL('../../src/client/destinations.js', import.meta.url), 'utf8');
test('trusted routes stay local and external destinations require an explicit choice', async () => {
  const handlers = {}, visits = [], warnings = [];
  let consent = false;
  const fixture = {
    document: { addEventListener(name, fn) { handlers[name] = fn; }, baseURI: 'https://game.example/' },
    location: new URL('https://game.example/'),
    window: { open: (...args) => visits.push(args), location: { assign: href => visits.push(href) } },
    t: (key, vars) => vars?.host || key,
    confirmAction: async options => { warnings.push(options.text); return consent; }
  };
  const visit = new Function(...Object.keys(fixture), code + '\nreturn visitDestination;')(...Object.values(fixture));
  assert.equal(await visit('/status'), true);
  assert.deepEqual(visits, ['https://game.example/status']);
  assert.equal(await visit('javascript:void(0)'), false);
  assert.equal(await visit('https://game.example@outside.example'), false);
  assert.equal(await visit('//outside.example/path?secret=hidden'), false);
  assert.deepEqual(warnings, ['https://outside.example']);
  consent = true;
  let prevented = false;
  handlers.auxclick({ target: { closest: () => ({ getAttribute: () => 'https://outside.example/page' }) }, button: 1,
    preventDefault() { prevented = true; }, stopImmediatePropagation() {} });
  await Promise.resolve();
  assert.ok(prevented);
  assert.deepEqual(visits.slice(1), [['https://outside.example/page', '_blank', 'noopener,noreferrer']]);
});
