// Run with SCRIPT=admin-configuration/floating-chat.mjs on an isolated test stack.
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { browser, call, GAME, register, RUN, signIn, sleep, sql } from './driver.mjs';
import { comeIn } from '../a11y/world.mjs';

const chrome = await browser();
const page = await chrome.tab();
const { click, fill, go, js, key, size, until } = page;
const player = 'Chat' + RUN;
const other = 'Talk' + RUN;
const wait = async expression => assert.ok(await until(expression, 7000), expression);
const see = selector => wait('!!document.querySelector(' + JSON.stringify(selector) + ')?.offsetWidth');
const fits = selector => wait(`(() => {
  const box = document.querySelector('${selector}').getBoundingClientRect();
  const bar = document.querySelector('.player-bottom').getBoundingClientRect();
  return box.width > 0 && box.bottom < bar.top && box.top >= 0 && box.left >= 0 && box.right <= innerWidth;
})()`);
const enabled = '[data-flag="floatingChat"]';
const unread = '[data-flag="chatUnread"]';
try {
  await register(player);
  await register(other);
  const token = await signIn(other);
  await size(1440, 900);
  await comeIn(page, player);
  await see('.chat-bubble');
  await fits('.chat-bubble');
  assert.ok(await js("document.querySelector('.chat-bubble').getBoundingClientRect().left > innerWidth / 2"));
  assert.equal(page.statuses.some(([, path]) => path.includes('/api/chat/channels')), false);
  await click('.chat-bubble');
  await see('.chat-compact #chat-text');
  await fits('.chat-popup');
  const channel = await js("document.querySelector('.chat-compact').dataset.channel");
  const post = async (text, retry = true) => {
    const answer = await call('POST', '/api/chat/channels/' + channel + '/lines', { token, body: { commandId: randomUUID(), text } });
    if (retry && answer.body.code === 'sending_too_fast') {
      await sleep(answer.body.retryAfterSeconds * 1000 + 100);
      return post(text, false);
    }
    assert.ok(answer.status < 300, answer.text);
  };
  await fill({ '#chat-text': 'Hello ' + RUN });
  await key('Enter');
  await wait(`document.querySelector('.chat-lines')?.innerText.includes('Hello ${RUN}')`);
  await fill({ '#chat-text': 'Draft' });
  await key('Escape');
  await wait("document.activeElement.matches('.chat-bubble')");
  await post('Received ' + RUN);
  await see('.chat-bubble .new-dot');
  await size(360, 680, true);
  await click('.chat-bubble');
  await wait("document.querySelector('#chat-text')?.value === 'Draft'");
  await fits('.chat-popup');
  await post('Live ' + RUN);
  await wait(`document.querySelector('.chat-lines')?.innerText.includes('Live ${RUN}')`);
  await click('.chat-caption a');
  await see('[data-view=chat] .chat-log');
  assert.equal(await js("document.querySelectorAll('.chat-dock, #chat-form').length"), 1);
  console.log('Passed chat send, receive, unread, draft, desktop, mobile, full view');
  await go(GAME + '/account/appearance');
  await see(enabled);
  await click(unread);
  await wait("!document.querySelector('[data-flag=chatUnread]').disabled");
  await js("(() => {const e=document.querySelector('[data-choice=chatPosition]'); e.value='left';e.dispatchEvent(new Event('change'));return true})()");
  await see('.chat-dock[data-side=left]');
  await click(enabled);
  await wait("!document.querySelector('.chat-dock')");
  await go(GAME + '/account/appearance');
  await see(enabled);
  assert.ok(await js("!document.querySelector('[data-flag=floatingChat]').checked && !document.querySelector('[data-flag=chatUnread]').checked && document.querySelector('[data-choice=chatPosition]').value === 'left'"));
  await click(enabled);
  await see('.chat-dock[data-side=left]');
  await fits('.chat-bubble');
  console.log('Passed account persistence and placement');
  await sql("UPDATE config_parameters SET current_value='false' WHERE parameter_key='chat.floating_enabled'");
  await go(GAME + '/account/appearance');
  await see('[data-look]');
  assert.ok(await js("!document.querySelector('.chat-dock, [data-chat-settings]')"));
  assert.deepEqual(page.errors, []);
  console.log('Passed administrator override');
} catch (error) {
  console.error(page.errors, page.statuses.slice(-14), (await page.text()).slice(-400));
  throw error;
} finally {
  await sql("UPDATE config_parameters SET current_value='true' WHERE parameter_key='chat.floating_enabled'");
  await chrome.close();
}
