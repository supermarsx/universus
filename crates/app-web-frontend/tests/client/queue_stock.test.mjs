import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const buildings = read('src/client/gameplay/buildings.js');
const queue = read('src/client/components.js');
const stock = { metal: 125000, crystal: 14, deuterium: 0 };
const STOCKS = Object.keys(stock);
const helpers = {
  STOCKS, numeric: Number, serverNow: () => 0, shortMoment: at => '@' + at, language: 'en-US',
  signed: value => (value >= 0 ? '+' : '') + value,
  tipCard: card => ' data-tip-card="' + encodeURIComponent(JSON.stringify(card)) + '"',
  RESOURCE_LABELS: Object.fromEntries([...STOCKS, 'energy'].map(key => [key, () => key])),
  isRunning: order => order.status === 'queued', buildingOrderTitle: order => order.itemType || order.buildingType,
  formatDuration: String, escapeHtml: String, t: key => key, formatNumber: String,
  formatCompact: value => value === 125000 ? '125K' : String(value), icon: key => '[' + key + ']',
  cancelButton: id => 'cancel-' + id
};
const render = new Function(...Object.keys(helpers),
  buildings.slice(buildings.indexOf('function queueStockEstimate'), buildings.indexOf('function buildingProduction')) +
  queue.slice(queue.indexOf('function queueItem'), queue.indexOf('const queueList')) +
  'return order => queueItem(buildingQueueItem(order));')(...Object.values(helpers));

function details(html) {
  assert.equal(html.match(/class="tip-word queue-stock/g)?.length, 1);
  assert.equal(html.match(/class="resource-/g)?.length, 3);
  return JSON.parse(decodeURIComponent(html.match(/data-tip-card="([^"]+)"/)[1]));
}

test('running construction shows compact completion stock with exact accessible values and no second payment', () => {
  const html = render({ status: 'queued', finishesInSeconds: 30, queueId: 7, buildingType: 'mine', resourceEstimate: {
    status: 'active', paid: true, completion: stock, cost: { ...stock, metal: 5 }, finishesInSeconds: 30
  } });
  assert.match(html, /≈<span>gameplay.queue.finish/);
  assert.match(html, /aria-label="[^"]*metal 125000 · crystal 14 · deuterium 0/);
  const card = details(html);
  assert.equal(card.title, 'mine');
  assert.equal(card.note, 'gameplay.queue.assumption');
  assert.deepEqual(card.rows.map(row => row[0]), ['gameplay.queue.paid', 'gameplay.queue.finish · @30']);
  assert.match(card.rows[1][1], /metal 125000/);
  assert.match(html, /metal\]125K/);
  assert.match(html, /cancel-7/);
  assert.doesNotMatch(html, /queue.after/);
});

test('waiting stock has one visible line and a breakdown of the payment, net change and completion', () => {
  const after = { metal: 15, crystal: 10, deuterium: 5 };
  const html = render({ status: 'waiting', orderId: 4, itemType: 'mine', resourceEstimate: {
    status: 'ready', before: { ...stock, deuterium: 7 }, after,
    cost: { metal: 124985, crystal: 4, deuterium: 2 },
    completion: { metal: 25, crystal: 10, deuterium: 1 }, startsInSeconds: 12, finishesInSeconds: 19
  } });
  assert.match(html, /≈<span>gameplay.queue.after/);
  assert.match(html, /metal\]15/);
  assert.doesNotMatch(html, /metal\]125K|deuterium\]1/);
  const card = details(html);
  assert.deepEqual(card.rows.map(row => row[0]), ['gameplay.queue.start · @12', 'gameplay.levels.cost',
    'gameplay.queue.after', 'gameplay.queue.change', 'gameplay.queue.finish · @19']);
  assert.equal(card.rows[3][1], 'metal +10 · crystal +0 · deuterium -4');
});

test('waiting moon keeps payment details accessible and short orders show only actual deficits', () => {
  const order = { status: 'waiting', orderId: 4, itemType: 'moon' };
  const ready = render({ ...order, resourceEstimate: { status: 'ready', before: stock, after: { ...stock, metal: 0 } } });
  assert.match(ready, /metal\]0/);
  assert.equal(details(ready).rows[1][0], 'gameplay.queue.after');
  assert.match(details(ready).rows[1][1], /metal 0/);
  assert.match(ready, /cancel-4/);
  const short = render({ ...order, resourceEstimate: { status: 'short', before: stock, shortfall: { energy: 7, crystal: 33, metal: 0 } } });
  assert.match(short, /queue.missing · crystal 33 · energy 7/);
  assert.match(short, /\[warning\]/);
  assert.match(short, /resource-crystal is-short/);
  assert.equal(details(short).rows[0][1], 'crystal 33 · energy 7');
  assert.doesNotMatch(short, /queue.after/);
  assert.match(render({ ...order, resourceEstimate: { status: 'skipped' } }), /queue.skipped/);
  assert.doesNotMatch(render({ ...order, resourceEstimate: null }), /queue-projection/);
});
test('construction capacity includes bonus slots, stays visible at zero and prevents overbooking', () => {
  const shared = read('src/client/gameplay/shared.js');
  const panel = new Function('escapeHtml', 'formatNumber', 'queueList', 'emptyState', 'tipText', 't', 'icon',
    shared.slice(shared.indexOf('function queuePanel'), shared.indexOf('function refundText')) + 'return queuePanel;')
    (String, String, String, String, value => ' data-tip="' + value + '"', key => key, String);
  assert.match(panel({ items: [], limit: 3 }), /0 \/ 3/);
  assert.match(panel({ items: [1], limit: 3, bonus: 2 }), /shell.queueBonus/);
  assert.match(panel({ items: [1,2], limit: 2 }), /queue-capacity is-full/);
  assert.doesNotMatch(panel({ items: [1] }), /queue-capacity/);
  const action = new Function('numeric', 'escapeHtml', 't', 'refusal', 'meta', 'STOCKS',
    buildings.slice(buildings.indexOf('function buildingActions'), buildings.indexOf('function wireDemolition')) + 'return buildingActions;')
    (Number, String, key => key, reason => ' disabled ' + reason, () => '', ['metal']);
  const deferred = (n, metal) => action({ quote: {metal: 100}, queueLimit: 2 }, 'Mine', true, false, null, n, {completion: {metal}});
  assert.doesNotMatch(deferred(0, 50), /data-pay-later/);
  assert.match(deferred(1, 50), /data-pay-later="risk"/);
  assert.match(deferred(1, 100), /data-pay-later="covered"/);
  assert.match(deferred(1, 120), /data-pay-later="covered"/);
  assert.match(deferred(1, undefined), /data-pay-later="check"/);
  assert.doesNotMatch(deferred(2, 50), /data-pay-later/);
  const build = n => action({ quote: {}, queueLimit: 2 }, 'Mine', true, false, null, n);
  assert.doesNotMatch(build(1), /disabled/);
  assert.match(build(2), /data-queue-busy disabled refusals.building_queue_full/);
});
