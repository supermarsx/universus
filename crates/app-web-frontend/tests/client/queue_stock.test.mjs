import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const buildings = read('src/client/gameplay/buildings.js');
const queue = read('src/client/components.js');
const stock = { metal: 125000, crystal: 14, deuterium: 0 };
const STOCKS = Object.keys(stock);
const helpers = {
  STOCKS, tipText: text => ' data-tip="' + text + '"', numeric: Number, serverNow: () => 0,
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

test('running construction shows compact completion stock with exact accessible values and no second payment', () => {
  const html = render({ status: 'queued', finishesInSeconds: 30, queueId: 7, buildingType: 'mine', resourceEstimate: { status: 'active', paid: true, completion: stock } });
  assert.match(html, /≈ gameplay.queue.finish/);
  assert.match(html, /aria-label="[^"]*metal 125000 · crystal 14 · deuterium 0/);
  assert.match(html, /data-tip="[^"]*metal 125000/);
  assert.match(html, /metal\]125K/);
  assert.match(html, /cancel-7/);
  assert.doesNotMatch(html, /queue.after/);
});

test('waiting moon shows stock either side of payment, short orders show only actual deficits', () => {
  const order = { status: 'waiting', orderId: 4, itemType: 'moon' };
  const ready = render({ ...order, resourceEstimate: { status: 'ready', before: stock, after: { ...stock, metal: 0 } } });
  assert.match(ready, /queue.start[\s\S]*queue.after[\s\S]*metal\]0/);
  assert.match(ready, /cancel-4/);
  const short = render({ ...order, resourceEstimate: { status: 'short', before: stock, shortfall: { energy: 7, crystal: 33, metal: 0 } } });
  assert.match(short, /queue.missing · crystal 33 · energy 7/);
  assert.match(short, /\[warning\]/);
  assert.doesNotMatch(short, /queue.after/);
  assert.match(render({ ...order, resourceEstimate: { status: 'skipped' } }), /queue.skipped/);
  assert.doesNotMatch(render({ ...order, resourceEstimate: null }), /queue-projection/);
});
