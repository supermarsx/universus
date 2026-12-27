import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = path => readFileSync(new URL(path, import.meta.url), 'utf8');

test('notification bursts preserve the strongest update and release subscriptions', () => {
  const document = new EventTarget();
  const modes = [];
  let push, timer, tick;
  const subscribe = new Function('document', 'realtime', 'setTimeout', 'clearTimeout', 'setInterval', 'clearInterval',
    source('../../src/client/social/notifications.js') + '\nreturn watchNotices;')(
    document, { on: f => { push = f; return () => { push = null; }; } },
    f => timer = f, () => { timer = null; }, f => tick = f, () => { tick = null; });
  const stop = subscribe(mode => modes.push(mode));
  push({data:{eventType:'notification.created'}});
  push({data:{eventType:'notification.read'}});
  push({data:{eventType:'notification.created'}});
  timer();
  document.hidden = true;
  push({type:'resync'});
  tick();
  assert.deepEqual(modes, ['reload']);
  document.hidden = false;
  document.dispatchEvent(new Event('visibilitychange'));
  timer();
  tick();
  timer();
  assert.deepEqual(modes, ['reload', 'reload', 'live']);
  stop();
  assert.equal(push, null);
  assert.equal(tick, null);
  assert.equal(timer, null);
});
