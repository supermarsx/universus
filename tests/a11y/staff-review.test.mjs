import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-' + file, import.meta.url), 'utf8');
const player = read('web-frontend/src/client/social/review.js');
const staff = read('admin-web/src/client/review.js');

test('only the matching staff tab can accept a review, and opening rechecks the live session', async t => {
  const requests = [];
  const server = createServer((req, res) => {
    requests.push(req.url);
    res.setHeader('content-type', 'text/html');
    res.end('<!doctype html><body></body>');
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  const origin = 'http://127.0.0.1:' + server.address().port;
  const chrome = await browser();
  t.after(() => chrome.close());
  const play = await chrome.tab();
  const review = await chrome.tab();
  const other = await chrome.tab();
  await play.go(origin + '/players');
  await play.js(`(() => {
    const me = { id: 8, universeId: 3, reviewTools: { player:true, chat:true, mode:'normal' } };
    const t = key => key, meta = () => '', escapeHtml = String, icon = () => '';
    const $$ = selector => [...document.querySelectorAll(selector)];
    const api = async () => me, withButtonLock = (_,cb) => cb(), notify = data => window.feedback = data.text;
    ${player}
    document.body.innerHTML = staffReview.control(me, 12) + staffReview.control(me, 12, 'trade')
      + staffReview.control(me, 12, 'alliance') + staffReview.control(me, 8)
      + staffReview.control({ ...me, reviewTools: { chat: true } }, 12);
    window.apply = staffReview.apply;
  })()`);
  assert.equal(await play.js('document.querySelectorAll("button").length'), 2);
  assert.equal(await play.js('apply("off"), document.querySelectorAll("button:not([hidden])").length'), 0);
  assert.equal(await play.js('apply("highlight"), document.querySelectorAll(\'[data-review-style="highlight"]:not([hidden])\').length'), 2);
  async function connect(tab, id) {
    await tab.go(origin + '/private');
    await tab.js(`(async () => {
      const apiPrefix = '/private', signedOutHandlers = new Set(), sessionTimes = {end: () => 10}, serverNow = () => 1;
      const can = () => true, signedOut = false, t = key => key;
      window.state = { open:true, review: { userId:${id}, universeId:3, shard:'a', player:true, chat:true } };
      window.calls = 0;
      const api = async path => {
        if (path !== '/api/admin/session') throw new Error('unexpected path');
        window.calls++;
        return structuredClone(state);
      };
      const visitStaffPage = async url => {
        await fetch(url);
        history.pushState(null, '', url.href);
      };
      const notify = ({text, action}) => {
        document.body.innerHTML = '';
        const button = document.createElement('button');
        button.textContent = text;
        if (action) button.onclick = action.run;
        document.body.append(button);
      };
      ${staff}
      await listenForReview();
    })()`);
  }
  await connect(review, 8);
  await connect(other, 9);
  await review.js(`document.body.innerHTML = '<div id="content"><input></div>', document.querySelector('input').dispatchEvent(new Event('input',{bubbles:true}))`);
  await play.js('document.querySelector(\'[data-review-room="trade"]\').click()');
  assert.ok(await review.until('document.body.textContent === "people.review.chat"', 2800));
  assert.equal(await other.js('document.body.textContent'), '');
  assert.equal(await review.js('window.calls'), 2);
  assert.ok(await play.until('window.feedback === "account.look.review_pending"', 2800));
  assert.equal(await review.js('location.pathname'), '/private');
  await review.js('state.review.chat = false');
  await review.js('document.querySelector("button").click()');
  assert.ok(await review.until('document.body.textContent === "people.review.unavailable"', 2800));
  await review.js('state.review.chat = true');
  await play.click('[data-review-room="trade"]');
  assert.ok(await play.until('window.feedback === "account.look.review_sent"', 2800));
  assert.ok(await review.until('location.pathname === "/private/chat-log"', 2800));
  assert.equal(await review.js('location.search'), '?universe=3&channel=trade&author=12');
  await connect(review, 8);
  await review.js('state.review.userId = 9');
  await play.js('document.querySelector(\'[data-review-room=""]\').click()');
  assert.ok(await review.until('document.body.textContent === "people.review.unavailable"', 2800));
  await review.js('state.review.userId = 8');
  await play.js('document.querySelector(\'[data-review-room=""]\').click()');
  assert.ok(await play.until('window.feedback === "account.look.review_sent"', 2800));
  assert.ok(await review.until('location.pathname === "/private/players"', 2800));
  assert.equal(await review.js('location.search'), '?id=12&shard=a');
  assert.equal(requests.filter(path => path.includes('?')).length, 2);
  assert.equal(await play.js('document.body.innerHTML.includes("/private")'), false);
});
