import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/social/chat_history.js', import.meta.url), 'utf8');
const start = Date.UTC(2026, 0, 3);
const line = (id, age = 0) => ({ id, authorId: id % 2, sentAt: new Date(start - age).toISOString() });

test('group only recent lines from the same author on the same day without hiding replies or roles', () => {
  const group = new Function(source + '\nreturn groupChatLine;')();
  const row = (changes = {}) => ({dataset:{author:'9',handle:'Mira',sent:'120',role:'moderator',day:'Tue',...changes}});
  const current = row();
  for (const prior of [undefined, row({author:'8'}), row({role:'admin'}), row({handle:'Max'}), row({day:'Mon'}), row({sent:'0'}), row({sent:'121'})]) {
    group(current, row({sent:'1'}));
    assert.equal(current.dataset.continued, '');
    group(current, prior);
    assert.equal(current.dataset.continued, undefined);
  }
  current.dataset.hasReply = '';
  group(current, row());
  assert.equal(current.dataset.continued, undefined);
});

function room(request, mine = false) {
  const children = [];
  const listeners = {};
  const quotes = new Map();
  const refreshed = [];
  const timers = new Map();
  let now = start;
  const element = {
    isConnected: true, setAttribute() {}, removeAttribute() {},
    addEventListener(type, cb) { listeners[type] = cb; }, removeEventListener(type) { delete listeners[type]; }
  };
  const older = { ...element };
  const scroll = {
    ...element, scrollTop: 0, clientHeight: 75, getBoundingClientRect: () => ({ top: 0 }),
    get scrollHeight() { return children.length * 25 + (older.hidden ? 0 : 20); }
  };
  const list = {
    children,
    get lastElementChild() { return children.at(-1); },
    querySelector(selector) { return children.find(row => selector === '[data-line="' + row.dataset.line + '"]'); },
    insertAdjacentHTML(where, html) {
      if (where === 'beforebegin') return;
      const rows = html.trim().split(' ').map(key => ({
        classList: { contains: cls => mine && cls === 'is-mine' },
        controls: new Set(['[data-chat-more]', '[data-edit-line]', '[data-delete-line]', '.chat-extra']),
        isConnected: true, dataset: { sent: start / 1000, line: key, author: String(Number(key) % 2) },
        getBoundingClientRect() {
          const top = children.indexOf(this) * 25 + (older.hidden ? 0 : 20) - scroll.scrollTop;
          return { top, bottom: top + 25 };
        },
        remove() { children.splice(children.indexOf(this), 1); this.isConnected = false; }
      }));
      if (where === 'afterbegin') children.unshift(...rows);
      else children.push(...rows);
    }
  };
  const bindings = {
    $: (selector, row) => selector === '.chat-lines' ? list
      : selector === '[data-quote]' ? quotes.get(row.dataset.line)
      : row.controls?.has(selector) ? { remove() { row.controls.delete(selector); } } : null,
    id: String, CSS: { escape: String }, serverNow: () => now, unixOf: date => Date.parse(date) / 1000,
    api: request, captureApi: async path => ({ ok: true, value: await request(path) }),
    tellRefusal: assert.fail, document: {}, emptyState: String, t: String,
    updateChatQuotes(nodes, source) {
      for (const quote of nodes) {
        refreshed.push(quote.id);
        quote.source = source?.dataset.line;
      }
    },
    window: { clearTimeout: key => timers.delete(key), setTimeout(cb, delay) { timers.set(cb, now + delay); return cb; } }
  };
  const create = new Function(...Object.keys(bindings), source + '\nreturn chatHistory;')(...Object.values(bindings));
  const history = create({ root: element, log: element, channel: { id: 8 }, scroll, older, lineHtml(line) {
    if (line.replyToId) quotes.set(String(line.id), { id: line.id, dataset: { quote: String(line.replyToId) } });
    return line.id + ' ';
  }, toEnd() {},
    updateLine(row, change) { row.updated = change.text; }, expireTools(row) { row.closed = true; } });
  return {
    ...history, older, scroll, listeners, children, quotes, refreshed, ids: () => children.map(row => Number(row.dataset.line)),
    advance(ms) { now += ms; for (const [cb, due] of [...timers]) if (due <= now) cb(); }
  };
}

test('only affected quotes refresh on older pages, new messages, edits, removal and blocking', async () => {
  const chat = room(async () => ({ lines: [line(1), line(2)], hasMore: false }));
  chat.loaded({ lines: [{ ...line(3), replyToId: 1 }, { ...line(4), replyToId: 2 }], hasMore: true });
  assert.equal(chat.quotes.get('3').source, undefined);
  await chat.listeners.click();
  assert.equal(chat.quotes.get('3').source, '1');
  assert.equal(chat.quotes.get('4').source, '2');
  chat.refreshed.length = 0;
  chat.append([line(5)]);
  assert.deepEqual(chat.refreshed, []);
  chat.edit({ lineId: 1, text: 'edited', editedAt: new Date(start + 1).toISOString() });
  assert.deepEqual(chat.refreshed, [3]);
  chat.remove(3);
  chat.remove(1);
  assert.deepEqual(chat.refreshed, [3], 'removed quotes are forgotten');
  chat.append([{ ...line(7), replyToId: 2 }]);
  chat.block(0);
  assert.equal(chat.quotes.get('7').source, undefined);
});

test('server deadlines close own actions independently and edits never extend either window', () => {
  const chat = room(assert.fail, true);
  chat.edit({ lineId: 7, text: 'live', editedAt: new Date(start + 1).toISOString() });
  chat.loaded({ lines: [{ ...line(7), text: 'old' }], hasMore: false });
  const row = chat.children[0];
  assert.equal(row.originalText, 'live');
  chat.advance(5 * 60000 - 1);
  assert(row.controls.has('[data-delete-line]'));
  chat.advance(1);
  assert(!row.controls.has('[data-delete-line]'));
  assert(row.controls.has('[data-chat-more]'));
  chat.edit({ lineId: 7, text: 'later', editedAt: new Date(start + 300001).toISOString() });
  assert.equal(row.originalText, 'later');
  chat.advance(25 * 60000);
  assert.equal(row.originalText, undefined);
  assert(row.closed);
  assert(!row.controls.has('[data-chat-more]'));
  assert.deepEqual(chat.ids(), [7]);
});

test('scrolling up loads one page and preserves a partially visible line even as Older disappears', async () => {
  const fetched = Promise.withResolvers();
  const calls = [];
  const chat = room(path => { calls.push(path); return fetched.promise; });
  chat.loaded({ lines: [3, 4, 5, 6, 7].map(n => line(n)), hasMore: true });
  chat.scroll.scrollTop = 55;
  chat.listeners.scroll();
  chat.scroll.scrollTop = 31;
  const row = chat.children[0];
  const before = row.getBoundingClientRect().top;
  chat.listeners.scroll();
  chat.listeners.click();
  chat.append([line(8)]);
  fetched.resolve({ lines: [line(1), line(2), line(3)], hasMore: false });
  await fetched.promise;
  assert.deepEqual(calls, ['/api/chat/channels/8/lines?before=3&limit=50']);
  assert.equal(row.getBoundingClientRect().top, before);
  assert.equal(chat.older.hidden, true);
  assert.deepEqual(chat.ids(), [1, 2, 3, 4, 5, 6, 7, 8]);
});

test('reconnect fills all missing pages without resetting history or duplicating live arrivals', async () => {
  const chat = room(async path => {
    if (path.includes('after=2&')) return { lines: [line(3), line(4)], hasMore: true };
    assert.match(path, /after=4&/);
    return { lines: [line(5)], hasMore: false };
  });
  chat.loaded({ lines: [line(1), line(2)] });
  const next = chat.catchUp();
  chat.append([line(5), line(6)]);
  chat.remove(4);
  await next;
  assert.deepEqual(chat.ids(), [1, 2, 3, 5, 6]);
  chat.block(1);
  assert.deepEqual(chat.ids(), [2, 6]);
});

test('a late history response cannot repopulate a folded dock or another channel', async () => {
  const fetched = Promise.withResolvers();
  const chat = room(() => fetched.promise);
  chat.loaded({ lines: [line(3)], hasMore: true });
  const loading = chat.listeners.click();
  chat.stop();
  fetched.resolve({ lines: [line(1), line(2)] });
  await loading;
  assert.deepEqual(chat.ids(), [3]);
  assert.deepEqual(chat.listeners, {});
});

test('both the 48-hour horizon and 5000-row limit apply while a room stays open', () => {
  const chat = room();
  const hours = 48 * 3600000;
  chat.loaded({ lines: [line(1, hours), line(2, hours - 1), line(3)] });
  assert.deepEqual(chat.ids(), [2, 3]);
  chat.advance(1);
  assert.deepEqual(chat.ids(), [3]);
  chat.append(Array.from({ length: 5001 }, (_, index) => line(index + 4)));
  assert.equal(chat.children.length, 5000);
  assert.equal(chat.ids()[0], 5);
  assert.equal(chat.older.hidden, true);
});
