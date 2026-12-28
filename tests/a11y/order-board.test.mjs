import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/' + file + '.js', import.meta.url), 'utf8');
const core = read('core'), shared = read('gameplay/shared'), buildings = read('gameplay/buildings');

test('ordering and cancelling preserve the live catalogue, position, keyboard focus and drafts', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(390, 740, true);
  await page.js(`(async () => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1"><style>.order-card { height:360px } button { padding:18px } .queue-panel li { height:100px } </style>';
    document.body.innerHTML = '<main></main>';
    const root = document.querySelector('main');
    const $ = (s, r=document) => r.querySelector(s), $$ = (s, r=document) => [...r.querySelectorAll(s)];
    const noop = () => {}, t = String, id = String, language = 'en-US', numeric = Number,
      escapeHtml = String, tipText = () => '', formatNumber = String, icon = String, fieldShare = () => '',
      formatDuration = String, meta = () => '', ruleKey = String, buildingName = String,
      chosenPlanet = async () => ({ planet: { id: 8, fieldsUsed: 1, fieldsMax: 30 } }),
      builtOutputs = () => [], pageHead = { fill:noop }, shell = { refresh:noop }, notify = noop,
      queueList = items => '<ol>' + items.map(item => '<li>' + item.action + '</li>').join('') + '</ol>',
      emptyState = () => '<p>Idle</p>', confirmAction = async () => true,
      readyToOrder = button => !button.hasAttribute('data-queue-busy'),
      loading = () => seen.loading++, finish = node => { node.dataset.loaded = 'true'; restoreFocus(node); },
      failure = (_, error) => { throw error; }, captureApi = async () => ({ok:false}),
      wireCatalogueTrees = noop, wireForecastNotice = noop, wireDemolition = noop, drawForecasts = noop,
      startCountdowns = noop, soon = noop, reloadView = noop, showWanted = noop, showEnergy = noop,
      buildingPlan = async () => null, forecastMode = () => '', queueStockEstimate = () => '',
      refusal = () => ' aria-disabled="true"';
    ${core.slice(core.indexOf('  function describeFocus'), core.indexOf('  function keepTyping'))}
    ${core.slice(core.indexOf('  async function withButtonLock'), core.indexOf('  /**',core.indexOf('  async function withButtonLock')))}
    ${shared.slice(shared.indexOf('  const stockOf'), shared.indexOf('  // --- Unit orders'))}
    ${buildings.slice(0, buildings.indexOf('  // The server projects'))}
    ${buildings.slice(buildings.indexOf('  function buildingQueueItem'), buildings.indexOf('  function buildingProduction'))}
    ${buildings.slice(buildings.indexOf('  function buildingActions'), buildings.indexOf('  function wireDemolition'))}
    const queue = [];
    window.seen = { loading:0, sent:0, cancelled:0 };
    const api = async path => path.endsWith('/build-queue') ? queue : path.endsWith('/buildings')
      ? BUILDING_GROUPS[0][1].map(buildingType => ({ buildingType, quote:{}, queueLimit:2, nextLevel:queue.length + 1 }))
      : { nodes:[] };
    const sendOnce = async (_, {buildingType}) => {
      queue.push({buildingType, status:'queued', levelTarget:1, finishesInSeconds:60, queueId: ++seen.sent});
      return queue.at(-1);
    };
    const send = async path => {
      seen.cancelled++;
      queue.splice(queue.findIndex(row => path.endsWith('/' + row.queueId + '/cancel')),1);
      return {};
    };
    const buildingCard = (item, _, context) => '<li class="order-card" data-card="' + item.buildingType + '"><span class="art"><img alt=""></span><div class="order-action">' +
      buildingActions(item, item.buildingType, false, false, null, context.queueSize) + '</div></li>';
    await loadBuildings(root);
    window.refresh = () => loadBuildings(root);
    const order = $('[data-build="solar_plant"]');
    order.focus();
    order.scrollIntoView({block:'center'});
    const top = order.getBoundingClientRect().top;
    const queuePanelNode = $('.queue-panel'), images = $$('.art img');
    window.state = () => [seen.loading,seen.sent,seen.cancelled,$$('[data-cancel]').length,
      queuePanelNode.isConnected,images.every(node => node.isConnected),order === document.activeElement,
      Math.abs(order.getBoundingClientRect().top - top) < 1,order.hasAttribute('data-queue-busy')];
    window.drafts = () => {
      const units = '<section class="queue-panel"></section><div role="tabpanel"><ul class="order-grid"><li class="order-card" data-card="cruiser"><div class="order-action"><form class="unit-form"><input id="count-cruiser"></form></div></li></ul></div>';
      orderBoard(root,9,units);
      const input = $('#count-cruiser');
      input.value = '27';
      input.focus();
      orderBoard(root,9,units);
      finishOrders(root);
      const next = $('#count-cruiser');
      const result = [next.value,next === document.activeElement];
      orderBoard(root,10,units);
      return [...result,$('#count-cruiser').value];
    };
  })()`);
  await page.key('Enter');
  assert.deepEqual(await page.js('state()'), [1,1,0,1,true,true,true,true,false]);
  await page.js('refresh()');
  await page.key('Enter');
  assert.deepEqual(await page.js('state()'), [1,2,0,2,true,true,true,true,true]);
  await page.click('[data-cancel="1"]');
  assert.deepEqual(await page.js('state().slice(0,6)'), [1,2,1,1,true,true]);
  assert.equal(await page.js('document.activeElement.dataset.cancel'), '2');
  await page.key('Enter');
  assert.equal(await page.js('document.activeElement.matches(".queue-panel h2")'), true);
  assert.deepEqual(await page.js('state().slice(0,6)'), [1,2,2,0,true,true]);
  assert.deepEqual(await page.js('drafts()'), ['27',true,'']);
});
