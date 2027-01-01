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

test('slow unread badge reads retain one trailing snapshot and stop at sign-out', async () => {
  const script = source('../../src/client/shell.js');
  const stop = new Set(), replies = [], counts = [];
  const refresh = new Function('signedOutHandlers', 'captureApi', 'numeric', 'drawUnread',
    script.slice(script.indexOf('function badgeReads('), script.indexOf('});', script.indexOf('if (answer.ok && current()) drawUnread')) + 3)
    + 'return refreshUnread;')(stop, () => new Promise(resolve => replies.push(resolve)), Number, count => counts.push(count));
  const pending = refresh();
  for (let i=0;i<30;i++) refresh();
  assert.equal(replies.length, 1);
  replies[0]({ok:false});
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(replies.length, 2);
  replies[1]({ok:true, value:{count:31}});
  await pending;
  const left = refresh();
  refresh();
  stop.forEach(run => run());
  replies[2]({ok:true, value:{count:32}});
  await left;
  assert.equal(replies.length, 3);
  assert.deepEqual(counts, [31]);
});

test('live inbox changes during a slow draw produce one trailing update and stop when leaving', async () => {
  let timer, leave;
  const draws = [];
  const subscribe = new Function('whenLeft','setTimeout','clearTimeout',
    source('../../src/client/social/messages.js') + '\nreturn inboxNews;')(
    (_,stop) => {leave = stop;}, run => timer = run, () => {timer = null;});
  const news = subscribe({isConnected:true}, () => new Promise(resolve => draws.push(resolve)));
  for(let i=0; i<20; i++) news();
  const reading = timer();
  for(let i=0; i<20; i++) news();
  await timer();
  assert.equal(draws.length, 1);
  draws[0]();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(draws.length, 2);
  news();
  leave();
  draws[1]();
  await reading;
  assert.equal(timer, null);
  assert.equal(draws.length, 2);
});
