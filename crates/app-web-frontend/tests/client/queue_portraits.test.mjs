import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../../src/client/' + file + '.js', import.meta.url), 'utf8');
const components = read('components');
const shared = read('gameplay/shared');
const art = read('gameplay/art').replace('@objects@', 'test|metal_mine:n lunar_base:p armour_technology:p cruiser:p rocket_launcher:p interplanetary_missile:p');
const queueItem = new Function('numeric', 'serverNow', 'escapeHtml', 'formatDuration', 't',
  shared.slice(shared.indexOf('const ruleKey'), shared.indexOf('const named')) + art +
  components.slice(components.indexOf('function queueItem'), components.indexOf('const queueList')) +
  'return queueItem;')(Number, () => 0, String, String, String);

test('active and waiting orders use the card portrait and retain progress and controls', () => {
  for (const [order, key] of [
    [{ buildingType: 'metalMine' }, 'metal_mine'],
    [{ itemType: 'lunar_base' }, 'lunar_base'],
    [{ techId: 'armorTechnology' }, 'armour_technology'],
    [{ shipType: 'cruiser' }, 'cruiser'],
    [{ shipType: 'rocketLauncher' }, 'rocket_launcher'],
    [{ shipType: 'interplanetaryMissile' }, 'interplanetary_missile']
  ]) {
    const running = queueItem({ order, title: key, remaining: 5, action: '<button>Cancel</button>' });
    assert.ok(running.includes('src="/static/object-' + key + '-128.test.webp"'));
    assert.match(running, /class="done".*data-ends="5000".*<button>Cancel/);
    assert.match(queueItem({ order, title: key }), /is-waiting.*queue-portrait.*loading="lazy"/);
  }
});

test('unknown items keep the progress icon without a broken image', () => {
  const html = queueItem({ order: { item: 'unknown' }, remaining: 10 });
  assert.match(html, /class="orbit"/);
  assert.doesNotMatch(html, /<img/);
});

test('overview keeps group icons beside links and puts photos with active orders', () => {
  const overview = read('gameplay/overview');
  const scope = {
    icon: name => '[' + name + ']', t: String, escapeHtml: String, isRunning: () => true,
    buildingOrderTitle: () => 'Mine', techName: String, unitName: String,
    queuePortrait: order => 'photo-' + order.id, numeric: Number, serverNow: () => 0, formatDuration: String
  };
  const work = new Function(...Object.keys(scope), overview.slice(overview.indexOf('function workList('),
    overview.indexOf('\n  }', overview.indexOf('function workList(')) + 4) + ';return workList;')(...Object.values(scope));
  for (const active of [false, true]) {
    const orders = active ? [{ id: 8 }] : [];
    const html = work(orders, orders, orders);
    for (const group of ['buildings', 'research', 'shipyard']) assert.ok(html.includes('<li>[' + group + ']<a href="/' + group + '">'));
    assert.equal(html.split('class="work-order">photo-8').length - 1, active ? 3 : 0);
  }
});
