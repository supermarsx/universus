import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = file => readFileSync(new URL('../../' + file, import.meta.url), 'utf8');
const sharedTiming = read('src/client/gameplay/shared.js').split('  let orderEndTime')[1].split('  /** One thing')[0];
const source = 'let orderEndTime' + sharedTiming + ['buildings', 'tips'].map(name => read('src/client/gameplay/' + name + '.js')).join('\n');
const messages = Object.assign({}, ...['gameplay', 'forecast', 'tooltips', 'shell'].map(name => JSON.parse(read('locales/en-US/' + name + '.json'))));
const queue = [{ status: 'queued', finishesInSeconds: 30 }, { status: 'waiting', finishesInSeconds: 55 }];
const item = {
  currentLevel: 2, nextLevel: 5, quote: { metal: 300, timeSeconds: 60 },
  levels: [{ level: 3, cost: { metal: 70 }, seconds: 15 }]
};
const energy = {
  net: 8, mines: [{ building: 'metal_mine', perHour: 31 }],
  afterQueue: {
    net: -10, mines: [{ building: 'metal_mine', perHour: 90 }],
    nextLevels: [{ building: 'metal_mine', gain: 8, net: -26 }],
    withoutQueue: [{ building: 'metal_mine', gain: 9, net: 1 }]
  }
};

function harness(preferences = {}, bindings = {}) {
  let now = 100000;
  const tips = {};
  const given = {
    captureApi: async () => ({ ok: true, value: preferences }),
    registerTip: (name, make) => { tips[name] = make; }, tipLive: (_, data) => data,
    t: (key, values) => messages[key].replace(/\{(\w+)\}/g, (_, field) => values[field]),
    priceOf: quote => ({ metal: quote.metal }), buildingName: String, numeric: Number,
    serverNow: () => now, MINE_OF: { metal_mine: 'metal' },
    RESOURCE_LABELS: { metal: () => 'Metal', energy: () => 'Energy' },
    formatNumber: String, formatDuration: seconds => seconds + 's', signed: String,
    shortMoment: epoch => '@' + epoch, amountsText: value => String(value.metal),
    escapeHtml: String, icon: String, tipText: () => '', meta: () => false, ...bindings
  };
  const methods = new Function(...Object.keys(given), source + '\nreturn { setOrderTiming, buildingPlan, buildingEstimates, forecastMode, wireForecastNotice, buildingEffectBadges, buildingFigures };')(...Object.values(given));
  const timing = { ok: true, value: preferences };
  methods.setOrderTiming(timing);
  return { ...methods, buildingPlan: queue => methods.buildingPlan(queue, timing), tips, advance: () => { now += 9000; } };
}

test('default shows duration and compares the independent next level, price, output and power', async () => {
  const { buildingPlan, buildingEstimates, tips, advance } = harness();
  const plan = await buildingPlan(queue);
  const result = buildingEstimates(item, 'metal_mine', energy, plan);
  assert.match(result.time, />60s</);
  assert.doesNotMatch(result.time, /data-ends|data-finish-seconds/);
  assert.equal(result.outlook, energy.afterQueue);
  const values = () => tips.order(result.hint).rows.map(row => row[1]);
  assert.deepEqual(values(), ['Level 5', '300', '55s', '60s', '115s', '@215', '90 → 98', '-10 → -26', 'Level 3', '70', '15s', '@115', '31 → 40', '8 → 1']);
  advance();
  assert.equal(values()[2], '46s');
  assert.equal(values()[3], '60s');
  assert.equal(values()[4], '106s');
  assert.equal(values()[5], '@215');
  assert.match(buildingEstimates(item, 'lunar_base', null, plan).time, />60s</);
});

test('player can show only the next standalone level and no queue countdown', async () => {
  const { buildingPlan, buildingEstimates, tips } = harness({ queueForecasts: false, compareForecasts: false });
  const result = buildingEstimates(item, 'metal_mine', energy, await buildingPlan(queue));
  assert.doesNotMatch(result.time, /data-ends/);
  assert.match(result.time, />60s</);
  assert.deepEqual(tips.order(result.hint).rows.map(row => row[1]), ['Level 3', '70', '15s', '@115', '31 → 40', '8 → 1']);
  assert.equal(item.quote.metal, 300);
});

test('total mode includes the live queue even when comparing unqueued output', () => {
  const { buildingPlan, buildingEstimates, advance } = harness({ orderTimeDisplay: 'total', queueForecasts: false });
  const plan = buildingPlan(queue);
  const render = () => buildingEstimates(item, 'metal_mine', energy, plan).time;
  assert.match(render(), /data-including-queue="155000" data-work="60">115s</);
  advance();
  assert.match(render(), />106s</);
});

test('finish time uses the cumulative queue once and keeps the actual order independent of the output comparison', () => {
  for (const queueForecasts of [true, false]) {
    const { buildingPlan, buildingEstimates, advance } = harness({ orderEndTime: true, queueForecasts });
    const plan = buildingPlan(queue);
    for (const key of ['metal_mine', 'lunar_base']) {
      const result = buildingEstimates(item, key, energy, plan);
      assert.match(result.time, /data-finish-seconds="60" data-finish-until="155000">@215</);
      advance();
    }
  }
});

test('empty, paused or demolition queues have no speculative completion time', async () => {
  const { buildingPlan } = harness();
  for (const orders of [[], [{ status: 'paused' }], [{ status: 'queued', isDemolition: true }]]) {
    assert.equal(await buildingPlan(orders), null);
  }
});

test('notice visibility is independent of calculation mode and staff cannot save for a player', async () => {
  const root = { dataset: {} };
  const hidden = harness({ showForecastNotice: false, queueForecasts: false });
  const chip = hidden.forecastMode(await hidden.buildingPlan(queue), root);
  assert.match(chip, /Without queue/);
  assert.match(chip, /appearance#building-forecasts/);
  assert.doesNotMatch(chip, /data-dismiss/);
  const staff = harness({}, { meta: () => true });
  const markup = staff.forecastMode(await staff.buildingPlan(queue), root);
  assert.match(markup, /data-dismiss="once"/);
  assert.doesNotMatch(markup, /data-dismiss="always"|href=/);
  assert.equal(staff.forecastMode(null, root), '');
});

test('dismiss once survives redrawing this visit, while always only stores the notice flag', async () => {
  for (const action of ['once', 'always', 'failure']) {
    const root = { dataset: {} };
    const button = () => ({ addEventListener(type, cb) { this[type] = cb; } });
    const once = button();
    const always = button();
    const saved = [];
    const errors = [];
    const indicator = { focus() { this.focused = true; } };
    const notice = { isConnected: true, contains: () => true, replaceWith(node) { assert.equal(node, indicator); } };
    const nodes = { '[data-forecast-notice]': notice, '[data-dismiss="once"]': once, '[data-dismiss="always"]': always, '.forecast-mode': indicator };
    const page = harness({}, {
      $: selector => nodes[selector], document: {}, withButtonLock: (_, cb) => cb(),
      jsonBody: JSON.stringify, notify: error => errors.push(error),
      api: async (path, request) => {
        if (action === 'failure') throw Error('offline');
        saved.push([path, request.method, JSON.parse(request.body)]);
      }
    });
    const plan = await page.buildingPlan(queue);
    assert.match(page.forecastMode(plan, root), /data-dismiss="always"/);
    page.wireForecastNotice(root);
    await (action === 'once' ? once : always).click();
    assert.deepEqual(saved, action === 'always' ? [['/api/themes/user/preferences', 'PUT', { showForecastNotice: false }]] : []);
    if (action === 'failure') {
      assert.equal(errors[0].tone, 'danger');
      assert.equal(once.disabled, false);
      assert.match(page.forecastMode(plan, root), /data-dismiss/);
    } else {
      assert.equal(indicator.focused, true);
      assert.doesNotMatch(page.forecastMode(plan, root), /data-dismiss/);
      assert.match(page.forecastMode(plan, root), /With queue/);
      if (action === 'once') assert.match(page.forecastMode(plan, { dataset: {} }), /data-dismiss/);
    }
  }
});

test('silo reminder keeps its link and separate preference, without writes in staff view', async () => {
  const script = read('src/client/gameplay/shipyard.js');
  const render = async (staff, enabled, once = false) => {
    const root = { dataset: once ? { siloDismissed: 'yes' } : {} };
    const noop = () => {};
    const env = {
      chosenPlanet: async () => ({ planet: { id: 1, defences: {} } }), id: String, t: String,
      escapeHtml: String, icon: String, meta: () => staff, loading: noop, FLYING: [], DEFENCES: [],
      api: async path => path.includes('tech-tree') ? { nodes: [] } : [], stockOf: noop,
      captureApi: async () => ({ ok: true, value: { showSiloNotice: enabled } }),
      presentUnits: () => [], isRunning: noop, pageHead: { fill: noop }, levelFact: noop,
      formatNumber: String, sum: noop, queuePanel: noop, unitQueueItem: noop, emptyState: noop,
      wantedTab: noop, tabStrip: noop, tabPanel: noop, keepTab: noop, bulkTable: noop, wireBulk: noop,
      $: noop, $$: () => [], wireUnitForms: noop, wireCancel: noop, drawForecasts: noop,
      setOrderTiming: noop, beginOrders: () => () => true, orderBoard: (node, _, html) => { node.innerHTML = html; },
      startCountdowns: noop, soon: noop, reloadView: noop, finishOrders: noop, showWanted: noop,
      failure: (_, err) => { throw err; }
    };
    await new Function(...Object.keys(env), script + '\nreturn loadDefences;')(...Object.values(env))(root);
    return root.innerHTML;
  };
  assert.match(await render(false, true), /href="\/missiles"[\s\S]*data-dismiss="once"[\s\S]*data-dismiss="always"/);
  assert.doesNotMatch(await render(true, true), /data-dismiss="always"/);
  assert.doesNotMatch(await render(false, false), /data-silo-notice/);
  assert.doesNotMatch(await render(false, true, true), /data-silo-notice/);
});

test('planetary defense totals only use completed units and current combat stats', () => {
  const script = read('src/client/gameplay/shipyard.js');
  const env = {
    FLYING: [], DEFENCES: ['rocket_launcher', 'gauss_cannon', 'ion_cannon'],
    combatFields: [['attack'], ['shield'], ['structure']], statLabel: String,
    statNumber: String, formatNumber: String, thingLink: String, unitName: String,
    tipCard: () => '', queuePortrait: row => row.shipType, t: String, escapeHtml: String, emptyState: String
  };
  const render = new Function(...Object.keys(env), script + '\nreturn defenceInventory;')(...Object.values(env));
  const held = new Map([['rocket_launcher', 3], ['gauss_cannon', 2], ['ion_cannon', 0], ['cruiser', 12]]);
  const rows = new Map([['rocket_launcher', {stats: {attack: 80, shield: 20, structure: 2000, hull: 200}}],
    ['gauss_cannon', {stats: {attack: 1100, shield: 220, structure: 35000, hull: 3500}}]]);
  const html = render(held, rows);
  assert.match(html, /count-badge">5</);
  assert.doesNotMatch(html, /ion_cannon|cruiser/);
  assert.deepEqual([...html.matchAll(/<dd>(\d+)<\/dd>/g)].map(m => Number(m[1])), [2440, 500, 76000, 7600]);
  assert.match(render(new Map(), rows), /no_defences/);
});

test('power plants use mine-style energy badges with gain and balance in the tooltip', async () => {
  const { buildingPlan, buildingEstimates, buildingEffectBadges, buildingFigures, tips } = harness({}, {
    signed: n => (n >= 0 ? '+' : '') + n, tipText: value => ` title="${value}"`
  });
  const solar = net => ({building:'solar_plant',net,gain:null});
  const grid = {net:-4, mines:[], afterQueue:{net:-51,mines:[],nextLevels:[solar(-9)],withoutQueue:[solar(38)]}};
  const plan = await buildingPlan(queue);
  const preview = queued => buildingEstimates(item, 'solar_plant', grid, {...plan,queued});
  const current = preview(true);
  assert.match(buildingEffectBadges(current.figures, ' data-tip'), /forecast-badge is-deficit.*<span>-51 → -9<\/span>/);
  assert.match(buildingEffectBadges(preview(false).figures, ' data-tip'), /class="forecast-badge".*<span>-4 → \+38<\/span>/);
  assert.deepEqual(tips.order(current.hint).rows.filter(row => row[0] === 'Energy').map(row => row[1]),
    ['-51 → -9 · +42 energy · 9 short', '-4 → +38 · +42 energy · 38 spare']);
  const plain = (net, next) => buildingEffectBadges(buildingFigures(next.building, { net, mines: [], nextLevels: [next] }));
  assert.match(plain(-10, {building:'fusion_reactor',net:0}), /\+10 energy · Demand met exactly.*<span>-10 → \+0<\/span>/);
  assert.match(plain(-5, solar(-5)), /\+0 energy · 5 short.*<span>-5 → -5<\/span>/);
});
