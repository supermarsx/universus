import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const source = readFileSync(new URL('../../crates/app-web-frontend/src/client/shell.js',import.meta.url),'utf8');

function harness(latency = 45) {
  let now = 0, id = 0, version = 0, mailPage = false;
  const timers = new Map(), listeners = new Set(), signedOutHandlers = new Set();
  const window = {
    setTimeout(run,delay) { timers.set(++id,{run,at:now+delay}); return id; },
    clearTimeout(key) { timers.delete(key); }
  };
  const realtime = {on(listener) { listeners.add(listener); return () => listeners.delete(listener); }};
  const from = (start,end) => source.slice(source.indexOf(start),source.indexOf(end,source.indexOf(start)));
  const calls = [], mail = [], shown = [];
  const load = () => new Promise(resolve => {
    const n=version;
    calls.push(n);
    window.setTimeout(()=>{shown.push(n);resolve();},latency);
  });
  const env = {load,window,realtime,signedOutHandlers, messageCounts:()=>{mail.push(version);},
    $:()=>mailPage,$$:()=>[1],meta:()=>'',signedOut:false};
  const install = new Function(...Object.keys(env),`
    let refreshing=null;
    ${from('function refresh() {','async function load()')}
    ${from('function watchShellNews(', 'function start() {')}
    ${from("$('#link-state').addEventListener", 'window.setInterval(drawResources').split('\n').slice(1).join('\n')}
    return refresh;
  `);
  const refresh = install(...Object.values(env));
  async function tick(ms) {
    const end=now+ms;
    for(;;) {
      const row=[...timers].filter(([,v])=>v.at<=end).sort((a,b)=>a[1].at-b[1].at)[0];
      if(!row) break;
      timers.delete(row[0]); now=row[1].at; row[1].run();
      await new Promise(resolve=>setImmediate(resolve));
    }
    now=end;
  }
  return {calls,mail,shown,refresh,tick,send(eventType='message.created'){
    version++;
    for(const fn of listeners)fn(eventType==='resync'?{type:'resync'}:{data:{eventType}});
  },showMail(){mailPage=true;},stop(){signedOutHandlers.forEach(fn=>fn());}};
}

test('twenty messages generate two shell snapshots and two mailbox updates, including the final change', async () => {
  const x = harness();
  for (let i=0; i<20; i++) { x.send(); await x.tick(10); }
  await x.tick(1000);
  assert.deepEqual(x.calls,[15,20]);
  assert.deepEqual(x.shown,[15,20]);
  assert.deepEqual(x.mail,[0,15,20]);
});

test('wait for a pending snapshot without blocking the mailbox or losing the last change', async () => {
  const x = harness(600);
  x.refresh();
  x.send('resync');
  await x.tick(170);
  x.send('message.edited');
  await x.tick(400);
  assert.deepEqual(x.mail,[0,1,2]);
  assert.deepEqual(x.calls,[0]);
  x.send('fleet.arrived');
  await x.tick(1500);
  assert.deepEqual(x.shown,[0,3]);
  assert.deepEqual(x.mail,[0,1,2]);
});

test('ignore changes after shutdown, including timers waiting for a slow response', async () => {
  for (const delay of [0,200]) {
    const x = harness(600);
    x.refresh();
    x.send('notification.created');
    await x.tick(delay);
    x.stop();
    x.send('resync');
    await x.tick(2000);
    assert.deepEqual(x.calls,[0]);
    assert.deepEqual(x.mail,[0]);
  }
});

test('a visit to Messages before the timer fires lets that page own the mail count', async () => {
  const x = harness();
  x.send('message.retracted');
  x.showMail();
  await x.tick(300);
  assert.deepEqual(x.mail,[0]);
  assert.deepEqual(x.shown,[1]);
});
