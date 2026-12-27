// Run directly with Node and Chrome. No server, credentials or real messages.
// Exercise the actual view with same-numbered channels on two different shards.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from './driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/' + file, import.meta.url), 'utf8');
const chrome = await browser();
try {
  const tab = await chrome.tab();
  await tab.size(360, 800, true);
  const css = ['tokens', 'base', 'components'].map(file => read('../app-web-frontend/src/styles/' + file + '.css'))
    .concat(read('src/styles/staff_chat.css')).join('\n')
    .replaceAll('static:archivo.woff2', 'data:font/woff2;base64,' + readFileSync(new URL('../../crates/app-web-frontend/static/fonts/archivo.woff2', import.meta.url)).toString('base64'));
  const setup = `(async () => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.body.innerHTML = '<div id="view"></div>';
    const style = document.createElement('style'); style.textContent = ${JSON.stringify(css)}; document.head.append(style);
    const $ = (selector, root = document) => root.querySelector(selector);
    const page = window.page = {};
    const escapeHtml = value => String(value).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
    const words = ${read('locales/de-DE/admin.json')};
    const t = key => words[key] || key;
    const loading = () => {}, finish = () => {}, failure = (_, error) => { throw error; };
    const registerView = (_, load) => { page.load = load; };
    const jsonBody = JSON.stringify, formatDateTime = String;
    const channels = [1, 2].map(id => ({ id: 1, name: 'General', universeId: id, universeName: 'U' + id, isGeneral: true }));
    const scopes = [1, 2].map(id => ({ id, name: 'U' + id, canCreate: id === 2 }));
    const messages = window.messages = { '1/1': ['first'], '2/1': ['second'] };
    const sent = window.sent = [];
    // The test tab is about:blank, outside an HTTPS context.
    let serial = 0;
    const crypto = { randomUUID: () => 'test-command-' + (++serial) };
    async function staffApi(path, options = {}) {
      const universeId = Number(options.headers?.['X-Universus-Universe']);
      const body = JSON.parse(options.body || '{}');
      if (options.method === 'POST') sent.push({ universeId, path, body });
      if (path === '/api/admin/chat/channels') {
        if (body.edit) {
          const room = channels.find(row => row.universeId === universeId && row.id === body.edit.id);
          Object.assign(room, body.edit, { revision: room.revision + 1 });
          return { channel: room };
        }
        if (!body.name) return { channels: structuredClone(channels), scopes };
        const channel = { id: 2, revision: 1, name: body.name, universeId, universeName: 'U' + universeId };
        channels.push(channel);
        messages[universeId + '/2'] = [];
        return { channel };
      }
      const [, channelId, after] = path.match(/channels\\/(\\d+)\\/lines(?:\\?after=(\\d+))?$/);
      const thread = messages[universeId + '/' + channelId];
      if (body.text) thread.push(body.text);
      return { lines: thread.map((text, index) => ({ id: index + 1, name: '<img>', text, sentAt: 1234567890, mine: index > 0 })).slice(Number(after || 0)) };
    }
    ${read('src/client/staff_chat.js')}
    await page.load($('#view'));
  })()`;
  await tab.js(setup);
  const log = 'document.querySelector(".staff-log")';
  const input = 'document.querySelector(".staff-compose textarea")';
  assert(await tab.js(log + '.textContent.includes("first")'));
  await tab.set('.staff-compose textarea', 'draft');
  await tab.js('messages["1/1"].push("<script>bad</script>") && page.refreshChat()');
  assert.equal(await tab.js(input + '.value'), 'draft');
  assert(await tab.js(log + '.textContent.includes("<script>bad</script>") && !document.querySelector(".staff-log :is(script,img)")'));
  await tab.set('[data-channel]', '2/1');
  assert(await tab.until(log + '.textContent.includes("second")'));
  assert.equal(await tab.js(input + '.value'), '');
  await tab.set('.staff-compose textarea', 'hello');
  await tab.click('.staff-compose button');
  assert(await tab.until(log + '.textContent.includes("hello")'));
  assert.equal(await tab.js('sent[0].universeId'), 2);
  assert(await tab.js('Boolean(sent[0].body.commandId)'));
  await tab.set('[data-channel]', '1/1');
  assert(await tab.until(input + '.value === "draft"'));
  await tab.click('summary');
  assert.equal(await tab.js('document.querySelector("details select").options.length'), 1);
  assert.equal(await tab.js('document.querySelector("[data-manage]").hidden'), true);
  await tab.set('details input', 'New channel');
  await tab.click('details button');
  assert(await tab.until('document.querySelector("h2").textContent.includes("New channel")'));
  assert(await tab.js('sent[1].universeId === 2 && sent[1].body.universeId === 2'));
  await tab.set('.staff-compose textarea', 'still a draft');
  await tab.click('[data-manage] summary');
  assert(await tab.until('document.querySelector("[data-manage] input").value === "New channel"'));
  await tab.set('[data-manage] input', 'Dispatch');
  await tab.set('[data-manage] select', 'archived');
  await tab.click('[data-manage] button');
  assert(await tab.until('document.querySelector("h2").textContent.includes("Dispatch")'));
  assert.equal(await tab.js(input + '.disabled'), true);
  await tab.click('[data-manage] summary');
  assert(await tab.until('document.querySelector("[data-manage] select").value === "archived"'));
  await tab.set('[data-manage] select', 'open');
  await tab.click('[data-manage] button');
  assert(await tab.until('!' + input + '.disabled'));
  assert.equal(await tab.js(input + '.value'), 'still a draft');
  assert.equal(await tab.js('sent[3].body.edit.revision'), 2);
  assert(await tab.js('document.documentElement.scrollWidth <= innerWidth'));
  assert.deepEqual(tab.errors, []);
  console.log('Staff chat channel isolation, live drafts, escaping, sending, creation and phone width passed');
} finally { await chrome.close(); }
