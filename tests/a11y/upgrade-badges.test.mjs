import { withFonts } from '../browser-fonts.mjs';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens', 'base', 'components', 'gameplay', 'tooltip'].map(file => read('src/styles/' + file + '.css')).join('\n'));
const shared = read('src/client/gameplay/shared.js');
const forecast = read('src/client/gameplay/forecast.js');
const buildings = read('src/client/gameplay/buildings.js');

test('requirements and storage badges open on tap and fit a narrow screen', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(360, 760, true);
  await page.cdp('Emulation.setTouchEmulationEnabled', { enabled: true });
  await page.js(`document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">'`);
  await page.js(`(() => {
    const texts = { ...${read('locales/en-US/gameplay.json')}, ...${read('locales/en-US/forecast.json')} };
    const language = 'en-US', signedOutHandlers = new Set(), numeric = Number;
    const escapeHtml = s => String(s).replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;');
    const t = (key, vars={}) => texts[key].replace(/\\{(\\w+)\\}/g, (_, key) => vars[key]);
    const icon = () => '<i class="icon"></i>', formatNumber = String, formatCompact = String, signed = n => '+' + n;
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    ${read('src/client/tooltip.js')}
    ${shared.slice(0, shared.indexOf('  const FLYING'))}
    ${shared.slice(shared.indexOf('  const requirementName'), shared.indexOf('  /** One thing that can be ordered'))}
    ${buildings.slice(buildings.indexOf('  function improvementBadge'), buildings.indexOf('  /** Works for planets and moons.', buildings.indexOf('  function improvementBadge')))}
    ${forecast.slice(forecast.indexOf('  function storageBadge'), forecast.indexOf('  /** The same in two'))}
    const STORAGES = {metal:'metal_storage', crystal:'crystal_storage'};
    const storage = storageBadge([{why:'storage',name:'metal',level:3},{why:'storage',name:'crystal',level:2}], {metal:42000,crystal:24000}, {metal:10000,crystal:10000});
    document.body.innerHTML = requirementList([{ id: 'researchLab', level: 4, currentLevel: 1, met: false }, { id: 'laser_technology', level: 2, currentLevel: 0, met: false }], { storage }) +
      improvementBadge({ currentLevel: 0, nextLevel: 1, levels: [{level:0,effects:{storage:10000}}, {level:1,effects:{storage:20000}}] }, 'metal_storage');
  })()`);
  for (const [selector, expected] of [['.need-badge', 'Build level 2'], ['.storage-need', 'Storage too small'], ['.forecast-badge', '+10000']]) {
    const point = await page.js(`(() => {
      const box = document.querySelector('${selector}').getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    })()`);
    await page.cdp('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [point] });
    await page.cdp('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    const result = await page.js(`(() => {
      const button = document.querySelector('${selector}');
      const tip = document.querySelector('#tip');
      const box = tip.getBoundingClientRect();
      return [tip.innerText, box.left >= 0 && box.right <= innerWidth, button.getAttribute('aria-describedby')];
    })()`);
    assert.ok(result[0].includes(expected), result[0]);
    if (selector === '.need-badge') {
      assert.equal(await page.js("document.querySelectorAll('.requirements li .need-badge').length"), 2);
      assert.equal(await page.js("document.querySelector('.requirements .order-caption').innerText.trim()"), 'Missing requirements');
      assert.equal(await page.js("document.querySelector('.need-badge').innerText.trim()"), '2');
      assert.ok(await page.js("Math.abs(document.querySelector('.need-count').getBoundingClientRect().height-28.8)<1"));
      assert.match(result[0], /Research laboratory/);
      assert.match(result[0], /1 → 4/);
      assert.match(result[0], /Laser technology/);
    }
    if (selector === '.storage-need') {
      assert.match(result[0], /Metal storage/);
      assert.match(result[0], /10000 → 42000/);
      assert.match(result[0], /Crystal storage/);
      assert.match(result[0], /Build level 3/);
      assert.equal(await page.js("document.querySelector('.storage-need').innerText.trim()"), '2');
      assert.equal(await page.js("document.querySelector('.need-badge').offsetTop === document.querySelector('.storage-need').offsetTop"), true);
    }
    assert.deepEqual(result.slice(1), [true, 'tip']);
    await page.key('Escape');
    assert.equal(await page.js("document.querySelector('[aria-describedby]') === null"), true);
  }
});

test('the affordability countdown sits directly below costs and stays compact at phone widths', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(360, 760, true);
  await page.js(`(() => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const escapeHtml = s => String(s).replaceAll('"','&quot;'), thingLink = String, icon = () => '<i class="icon"></i>';
    const t = key => ({'forecast.enough_in':'Enough in','gameplay.levels.cost':'Cost', 'gameplay.effects':'Effects'})[key];
    const costList = () => '<ul class="cost"><li>1,100</li><li>750</li><li>150</li></ul>';
    const tipLive = () => '', $ = (s, root) => root.querySelector(s);
    ${shared.slice(shared.indexOf('  function orderCard'), shared.indexOf('  const levelChip'))}
    ${forecast.slice(forecast.indexOf('  const waitMark'), forecast.indexOf('  /** A moon has'))}
    document.body.innerHTML = '<ul>' + orderCard({symbol:'test',title:'Mine',cost:{},stock:{},forecasts:'Speed'}) + '</ul>';
    const mark = document.querySelector('[data-mark]');
    drawMark(mark, {icons:['wait'],text:'2h 16m',label:'Enough in 2h 16m'});
    window.clearMark = () => drawMark(mark, {});
  })()`);
  const result = await page.js(`(() => {
    const rect = selector => document.querySelector(selector).getBoundingClientRect();
    const cost = rect('.order-prices'), mark = rect('.order-prices ~ .order-wait .wait-mark');
    return [Math.abs(rect('.wait-caption').left - cost.left) < 1 && mark.left > rect('.wait-caption').right, Math.abs(mark.top - cost.bottom - 6) < 1,
      mark.height < 30, mark.right <= innerWidth, rect('.order-wait ~ .order-line').top > mark.bottom];
  })()`);
  assert.deepEqual(result, [true, true, true, true, true]);
  assert.ok(await page.js("clearMark(),document.querySelector('.order-wait').offsetWidth === 0"));
  assert.deepEqual(page.errors, []);
});

test('real cost, energy, availability, upgrade and remaining time badges share a compact grid', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  const pictures = Object.fromEntries(['metal', 'crystal', 'deuterium', 'energy', 'metal_mine', 'shipyard'].map(name =>
    [name, 'data:image/webp;base64,' + readFileSync(new URL('../../crates/app-web-frontend/static/objects/' + name + '-128.webp', import.meta.url)).toString('base64')]));
  const parts = read('src/client/components.js');
  const shell = read('src/styles/shell.css');
  await page.js(`(async () => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css + shell + read('src/styles/resource_pictures.css'))};
    const pictures = ${JSON.stringify(pictures)}, art = { resourceUrl: name => pictures[name] || '' };
    const texts = { ...${read('locales/en-US/shell.json')}, ...${read('locales/en-US/forecast.json')}, ...${read('locales/en-US/gameplay.json')} };
    const language = 'en-US', signedOutHandlers = new Set(), numeric = Number, serverNow = Date.now;
    const escapeHtml = s => String(s).replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;');
    const t = (key, vars = {}) => (texts[key] || key).replace(/\\{(\\w+)\\}/g, (_, key) => vars[key]);
    const formatNumber = v => v.toLocaleString('en-US'), thingLink = (_, title) => title;
    const formatDuration = () => '1h 45m 30s', $ = (s, root = document) => root.querySelector(s), meta = () => '';
    ${read('src/client/tooltip.js')}
    ${parts.slice(parts.indexOf('  const icon ='), parts.indexOf('  /** \`tone\`'))}
    ${parts.slice(parts.indexOf('  const RESOURCE_LABELS'), parts.indexOf('  /** Counts down'))}
    ${shared.slice(shared.indexOf('  function orderCard'), shared.indexOf('  const levelChip'))}
    ${forecast.slice(forecast.indexOf('  const waitMark'), forecast.indexOf('  /** A moon has'))}
    registerTip('wait', () => ({ title: 'Enough in 2h 16m' }));
    ${shared.split('\n').find(line => line.includes('const levelChip ='))}
    ${buildings.slice(buildings.indexOf('  function catalogueInfo'), buildings.indexOf('  function wireCatalogueTrees'))}
    ${shared.slice(shared.indexOf('  function queueBreakdown'), shared.indexOf('  function orderCard'))}
    const showOrderEndTime = () => false, orderDurationMode = 'both';
    const scene = (title, key, cost) => orderCard({
      seconds: 12300, until: serverNow() + 180000,
      title, symbol: 'b-' + key, cost, stock: { metal: 0, crystal: Infinity, deuterium: Infinity },
      portrait: '<span class="art"><img src="' + pictures[key] + '" alt=""></span>',
      mark: '<li class="resource-energy energy-mark"><button type="button" class="tip-word" data-tip="Energy">' + icon('energy') + '<span>82</span></button></li>',
      forecastTime: '<span class="order-time">' + icon('clock') + '<button type="button" class="tip-word" data-tip="Build duration">3h 25m</button></span>',
      forecasts: '<button class="forecast-badge" data-tip="Production">' + icon('metal') + '<span>+2,450/h</span></button>',
      ...catalogueInfo([], {}, title, 11), action: '<div class="building-actions"><button data-build>Build level 12</button><button data-output>' + icon('energy') + '</button><button data-demolish>' + icon('demolish') + '</button></div>'
    });
    document.body.style.padding = '12px';
    document.body.innerHTML = '<div hidden>' + ${JSON.stringify(read('static/icons.svg'))} + '</div>' +
      queueList([{ title: 'Metal mine', detail: 'Level 11', remaining: 6330, total: 7200, action: '<button class="secondary compact-button">Cancel</button>' }]) +
      '<ul class="order-grid">' + scene('Metal mine', 'metal_mine', { metal: 34000, crystal: 8110, deuterium: 75 }) +
      scene('Shipyard', 'shipyard', { metal: 123456789012, crystal: 1234567890, deuterium: 12345678 }) + '</ul>';
    document.querySelectorAll('[data-mark]').forEach(mark => drawMark(mark, {icons:['wait'],text:'2h 16m',label:'Enough in 2h 16m'}));
    $('.queue-time').tabIndex = 0;
    $('.queue-time').dataset.tipLive = 'end';
    await Promise.all([...document.images].map(img => img.decode()));
    await document.fonts.ready;
  })()`);
  for (const width of [320, 390, 768, 1024]) {
    await page.size(width, 940, width < 500);
    const problems = await page.js(`(() => {
      const bad = [];
      for (const head of document.querySelectorAll('.building-tools')) {
        if (head.getBoundingClientRect().top < head.parentElement.querySelector('.order-pay').getBoundingClientRect().bottom) bad.push('actions above costs');
        const [tree, level] = [...head.parentElement.querySelectorAll('.order-head .facility-level > *')].map(element => element.getBoundingClientRect());
        const chip = head.parentElement.querySelector('.facility-level .level-chip');
        if (chip.textContent !== 'Level 11' || chip.querySelector('b').textContent !== '11' ||
            chip.scrollWidth > chip.clientWidth || level.right > head.parentElement.getBoundingClientRect().right ||
            Math.abs(level.height - 24) > 1 || getComputedStyle(chip).fontVariantNumeric !== 'tabular-nums') bad.push('level tag');
        if (Math.abs(tree.height - level.height) > 2 || tree.right > level.left || Math.abs(tree.y + tree.height / 2 - level.y - level.height / 2) > 1 || tree.bottom > head.parentElement.querySelector('.order-pay').getBoundingClientRect().top) bad.push('tree and level');
        const [build, output, demolish] = [...head.querySelectorAll('button')].map(button => button.getBoundingClientRect());
        if (Math.abs(build.left - head.getBoundingClientRect().left) > 1 || demolish.right > head.getBoundingClientRect().right + 1 || output.left < build.right - 1) bad.push('footer controls');
      }
      const boxes = '.cost li, .wait-mark, .order-time, .order-breakdown, .forecast-badge';
      for (const pay of document.querySelectorAll('.order-pay')) {
        const bounds = pay.getBoundingClientRect();
        let prior;
        for (const badge of pay.querySelectorAll(boxes)) {
          const box = badge.getBoundingClientRect();
          if (box.left < bounds.left - 1 || box.right > bounds.right + 1 || badge.scrollWidth > badge.clientWidth + 1) bad.push('overflow ' + badge.className);
          if (badge.matches('.order-breakdown')) {
            if (!badge.textContent.includes('Queue wait') || !badge.textContent.includes('Total incl. queue') ||
                badge.querySelectorAll('strong').length !== 2 || box.height > 42) bad.push('queue timing');
          } else if (Math.abs(box.height - 28.8) > 1 || getComputedStyle(badge).borderTopWidth === '0px') bad.push(badge.className + ' height ' + box.height);
          if (prior) {
            const gap = Math.abs(prior.top - box.top) < 1 ? box.left - prior.right : box.top - prior.bottom;
            if (Math.abs(gap - 6) > 1) bad.push(badge.className + ' gap ' + gap);
          }
          prior = box;
        }
      }
      if (document.documentElement.scrollWidth > innerWidth) bad.push('page overflow');
      const style = sel => getComputedStyle(document.querySelector(sel));
      for (const prop of ['height','paddingInline','borderRadius','backgroundColor','fontSize','fontWeight']) {
        if (style('.wait-mark')[prop] !== style('.order-time')[prop]) bad.push('different timer ' + prop);
      }
      const tones = ['.wait-mark', '.order-time', '.queue-time'].map(sel => getComputedStyle(document.querySelector(sel)).color);
      if (new Set(tones).size !== 3) bad.push('ambiguous clocks');
      return bad;
    })()`);
    assert.deepEqual(problems, [], 'at ' + width + ': ' + problems.join(', '));
  }
  await page.key('Tab');
  for (const selector of ['.cost .is-short', '.energy-mark button', '.wait-mark', '.order-time button', '.forecast-badge', '.queue-time']) {
    await page.js(`document.querySelector('${selector}').focus()`);
    assert.equal(await page.js(`document.activeElement.getAttribute('aria-describedby') === 'tip' && Boolean(document.getElementById('tip'))`), true, selector);
    await page.key('Escape');
  }
  assert.deepEqual(page.errors, []);
});

test('queued upgrade details separate a single payment from running demand and show the actual target', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  const details = read('src/client/gameplay/details.js');
  const result = await page.js(`(() => {
    const texts = ${read('locales/en-US/gameplay.json')};
    const t = (key, vars = {}) => texts[key].replace('{level}', vars.level);
    const $ = (s, root) => root.querySelector(s), $$ = (s, root) => [...root.querySelectorAll(s)];
    const numeric = Number, escapeHtml = String, formatNumber = String, language = 'en-US';
    const icon = String, formatDuration = n => n+'s', costList = () => 'price';
    ${details.slice(details.indexOf('  function orderSummary'), details.indexOf('  // Keep the live tree'))}
    document.body.innerHTML = '<div id="source" data-level="2"><button data-build aria-label="Build level 4"></button><div class="order-pay" data-target-level="4" data-duration="65"><ul class="cost"><li>200 metal</li><li class="energy-mark"><button aria-label="Uses 7 energy">7</button></li></ul><button class="forecast-badge"><span class="sr-only">Metal/h</span>24 → 30</button><div class="order-wait"><button data-mark aria-label="Enough in 20s"></button></div></div></div><dialog open></dialog>';
    const source = document.querySelector('#source'), dialog = document.querySelector('dialog');
    dialog.innerHTML = orderSummary(source, $('.order-pay', source));
    const levels = [2,3,4].map(level => ({level, seconds:65, effects:{metalPerHour:level*6}}));
    catalogueLevels(dialog, source, {dataset:{levels:JSON.stringify(levels)}}, false);
    return [$('.cost', dialog).textContent, $('.summary-wait',dialog).textContent,
      $('.energy-impact',dialog).textContent, $('.effect-name',dialog).textContent,
      $('[data-step="next"] th', dialog).textContent, $('.level-change',dialog).textContent];
  })()`);
  assert.deepEqual(result, ['200 metal','Enough in 20s','Uses 7 energy','Metal/h','4 Next','Change +6']);
});

test('building orders keep busy locks and confirm deferred payment until dismissed', async t => {
  const components = read('src/client/components.js');
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(360, 760, true);
  await page.js(`(() => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css + read('src/styles/order_readiness.css'))};
    const texts = { ...${read('locales/en-US/gameplay.json')}, ...${read('locales/en-US/tooltips.json')}, ...${read('locales/en-US/forecast.json')} };
    const t = (key, vars = {}) => texts[key].replace(/\\{(\\w+)\\}/g, (_, key) => vars[key]);
    const language = 'en-US', signedOutHandlers = new Set(), numeric = Number, escapeHtml = String, icon = String;
    const $ = (s, root = document) => root.querySelector(s), $$ = (s, root) => root.querySelectorAll(s);
    ${read('src/client/tooltip.js')}
    ${shared.slice(0, shared.indexOf('  const FLYING'))}
    ${shared.slice(shared.indexOf('  function wireOrder'), shared.indexOf('  // --- Unit orders'))}
    ${buildings.slice(buildings.indexOf('  function buildingActions'), buildings.indexOf('  function wireDemolition'))}
    ${forecast.slice(forecast.indexOf('  function describeOrder'), forecast.indexOf('  function drawWays'))}
    ${shared.slice(shared.indexOf('  let orderEndTime'), shared.indexOf('  function showOrderEndTime'))}
    ${components.slice(components.indexOf('  function confirmAction'), components.indexOf('  const NOTICE_ICONS'))}
    texts['shell.cancel'] = 'Cancel';
    const openDialog = dialog => {
      $('[data-close]', dialog).onclick = () => dialog.close();
      dialog.showModal();
    };
    const meta = () => '', answers = {drop() {}}, jsonBody = JSON.stringify;
    const api = async (_, options) => operations.push(JSON.parse(options.body));
    const drawWait = line => describeOrder(line, {}, line.dataset.missing || '', true);
    const withButtonLock = (_, send) => send(), shell = { refresh() {} };
    window.operations = [];
    const notify = () => operations.push('notice');
    const STOCKS = ['metal','crystal','deuterium'];
    window.showLab = (upgradeBusy, waiting = 0, completion) => {
      const lab = buildingActions({ buildingType: 'researchLab', currentLevel: 3, nextLevel: 4, quote: {metal:100,crystal:20,deuterium:0}, upgradeBusy }, 'Laboratory', false, false, null, waiting, {completion});
      document.body.innerHTML = '<div class="order-card"><div class="order-action"><p data-shortfall></p>' + lab + '</div><div data-wait></div></div>';
      wireOrder(document.body, '[data-build]', () => operations.push('order'), () => {});
      if (waiting) $('[data-wait]').dataset.missing = 'Missing: 40 metal.';
      drawWait($('[data-wait]'));
    };
    showLab(true);
  })()`);
  await page.key('Tab');
  assert.match(await page.js("document.querySelector('#tip')?.innerText || ''"), /laboratory is busy/);
  assert.equal(await page.js("getComputedStyle(document.activeElement).filter.includes('grayscale')"), true);
  await page.key('Enter');
  await page.js("document.querySelector('[data-build]').click()");
  assert.deepEqual(await page.js('operations'), []);
  await page.js("showLab(false), document.querySelector('[data-build]').click()");
  assert.deepEqual(await page.js('operations'), ['order', 'notice']);
  const click = selector => page.js(`document.querySelector('${selector}').click()`);
  const normal = await page.js("getComputedStyle(document.querySelector('[data-build]')).backgroundColor");
  await page.js('operations.length = 0, showLab(false, 1, {metal:100,crystal:20,deuterium:0})');
  assert.match(await page.js("document.querySelector('[data-shortfall]').innerText"), /Enough resources expected at start/);
  await click('[data-build]');
  assert.deepEqual(await page.js('operations'), ['order','notice']);
  assert.equal(await page.js("!!document.querySelector('dialog')"), false);
  await page.js('operations.length = 0, showLab(false, 1, {metal:120,crystal:19,deuterium:0})');
  assert.notEqual(await page.js("getComputedStyle(document.querySelector('[data-build]')).backgroundColor"), normal);
  await click('[data-build]');
  assert.match(await page.js("document.querySelector('dialog').innerText"), /Missing: 40 metal. Payment is due/);
  await click('[data-remember]');
  await click('[data-close]');
  await page.until("!document.querySelector('dialog')");
  assert.deepEqual(await page.js('operations'), []);
  await click('[data-build]');
  await click('[data-remember]');
  await click('[data-confirm]');
  await page.until("operations.length === 3");
  assert.deepEqual(await page.js('operations'), [{confirmQueuePayment:false}, 'order', 'notice']);
  await click('[data-build]');
  assert.deepEqual(await page.js('operations.slice(3)'), ['order', 'notice']);
  assert.ok(await page.js("!!document.querySelector('[data-payment-warning]')"));
  assert.deepEqual(page.errors, []);
});

test('the facility arrow navigates and the rest of the picture opens details', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(360, 760, true);
  await page.js(`(() => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css + read('src/styles/portrait_light.css'))};
    const texts = ${read('locales/en-US/gameplay.json')};
    const t = key => texts[key] || key, numeric = Number, formatNumber = String, escapeHtml = String, language = 'en-US';
    const $ = (s, root = document) => root.querySelector(s), $$ = (s, root) => [...root.querySelectorAll(s)];
    const openDialog = dialog => dialog.showModal(), icon = () => '', tipText = () => '';
    ${read('src/client/gameplay/art.js').replace('@objects@', '123|shipyard:n')}
    ${shared}
    ${read('src/client/gameplay/details.js')}
    ${buildings.slice(buildings.indexOf('  function catalogueInfo'), buildings.indexOf('  function wireCatalogueTrees'))}
    document.body.innerHTML = '<ul class="order-grid">' + orderCard({ symbol: 'b-shipyard', title: 'Shipyard', key: 'shipyard', level: 2, ...catalogueInfo([], {}, 'Shipyard', 2) }) + '</ul>';
    document.addEventListener('click', event => {
      const link = event.target.closest('a');
      if (link && !event.defaultPrevented) {
        window.destination = link.getAttribute('href');
        event.preventDefault();
      }
    });
  })()`);
  const result = await page.js(`(() => {
    const rect = selector => document.querySelector(selector).getBoundingClientRect();
    const card = rect('.art'), link = rect('.facility-link');
    const storage = document.querySelector('[data-storage-way]');
    storage.hidden = false;
    storage.innerHTML = '<a class="wait-way" href="/buildings?for=metal_storage">M</a>';
    const shortcut = rect('.art .wait-way');
    if (shortcut.right > link.left || shortcut.bottom > card.bottom || card.bottom - shortcut.bottom > 12) return [shortcut.toJSON(), link.toJSON(), card.toJSON()];
    document.elementFromPoint(shortcut.x + shortcut.width / 2, shortcut.y + shortcut.height / 2).click();
    if (window.destination !== '/buildings?for=metal_storage' || document.querySelector('dialog')) return [window.destination,document.elementFromPoint(shortcut.x + shortcut.width / 2, shortcut.y + shortcut.height / 2).className];
    document.elementFromPoint(link.x + link.width / 2, link.y + link.height / 2).click();
    const navigated = window.destination === '/shipyard' && !document.querySelector('dialog');
    document.elementFromPoint(card.x + card.width / 2, card.y + card.height / 2).click();
    return [card.right - link.right < 12 && card.bottom - link.bottom < 12, navigated,
      !!document.querySelector('dialog[open] .level-chip'), !document.querySelector('dialog :is(.facility-link, .building-tree)')];
  })()`);
  assert.deepEqual(result, [true, true, true, true]);
  assert.deepEqual(page.errors, []);
});

test('unit quantity buttons preview without submitting, respect limits and use live Max', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(320, 740, true);
  await page.js(`(() => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const texts = { ...${read('locales/en-US/gameplay.json')}, ...${read('locales/en-US/refusals.json')}, ...${read('locales/en-US/tooltips.json')} };
    const t = (key, vars = {}) => texts[key].replace(/\\{(\\w+)\\}/g, (_, key) => vars[key]);
    const escapeHtml = String, numeric = Number, language = 'en-US', signedOutHandlers = new Set();
    const formatNumber = String, formatCompact = String, art = { html: () => '<span class="art"></span>' };
    const icon = name => ['minus','plus','quantity-max'].includes(name) ? '<svg class="icon"><use href="#'+name+'"/></svg>' : name, thingLink = String, costList = cost => '<ul class="cost"><li>'+cost.metal+'</li></ul>', formatDuration = String;
    const $ = (s, root = document) => root.querySelector(s), $$ = (s, root = document) => [...root.querySelectorAll(s)];
    const resourceName = String;
    const feedback = (form, text) => $('.form-feedback', form).textContent = text;
    const priceLine = (cost, stock, units) => '<div data-wait=\"' + JSON.stringify({units}).replaceAll('"','&quot;') + '\"></div>';
    window.previews = window.sent = 0;
    const drawWait = () => window.previews++;
    ${read('src/client/tooltip.js')}
    ${shared}
    const orderTip = () => ({title:'Cost'});
    const options = [{ shipType:'smallCargo', metal: 20, buildTimeSeconds: 30, maxPerOrder: 111 }, { shipType:'rocketLauncher', metal: 10, buildTimeSeconds: 45, maxPerPlanet: 1 }];
    document.body.innerHTML = '<div hidden>' + ${JSON.stringify(read('static/icons.svg'))} + '</div><ul class="order-grid">' + options.map(option => unitCard(option, {metal: 100}, 0)).join('') + '</ul>';
    document.addEventListener('submit', event => { event.preventDefault(); window.sent++; }, true);
    wireUnitForms(document, options, () => {}, () => {});
  })()`);
  const result = await page.js(`(() => {
    const form = document.querySelector('.unit-form'), input = form.querySelector('input');
    const [minus, plus, max] = form.querySelectorAll('.unit-steps button');
    const delta = button => (button === minus ? '−' : '+') + button.dataset.tip.match(/[0-9]+/)[0];
    const values = [minus.disabled, delta(plus)];
    for (let n=0;n<5;n++) plus.click();
    values.push(input.value,delta(minus),delta(plus));
    plus.click(); plus.click(); plus.click(); plus.click();
    values.push(input.value,delta(minus),delta(plus));
    plus.click(); plus.click(); plus.click();
    values.push(input.value,delta(plus));
    plus.click(); plus.click();
    values.push(input.value,plus.getAttribute('aria-disabled'));
    minus.click();
    values.push(input.value);
    max.dataset.most = '8'; max.click();
    values.push(input.value, delta(minus), delta(plus));
    input.value = '11'; input.dispatchEvent(new Event('input'));
    return [...values,window.sent];
  })()`);
  assert.deepEqual(result, [true,'+1','5','−1','+5','25','−5','+25','100','+11','111','true','100','8','−3','+2',0]);
  assert.deepEqual(await page.js(`[...document.querySelectorAll('.unit-totals > *')].map(e=>e.textContent.trim())`),
    ['Total cost','220','Batch time','clock330']);
  await page.js("document.querySelectorAll('.unit-form')[1].querySelector('[data-unit-step=\"1\"]').click()");
  assert.equal(await page.js("document.querySelectorAll('.unit-totals .order-time')[1].textContent"), 'clock45');
  assert.deepEqual(await page.js(`(() => {
    const form=document.querySelectorAll('.unit-form')[1];
    const [minus,plus]=form.querySelectorAll('[data-unit-step]');
    const blocked=plus.getAttribute('aria-disabled');
    minus.click();
    return [blocked, form.querySelector('input').value, minus.disabled, form.querySelector('[data-unit-total]').hidden];
  })()`), ['true','',true,true]);
  assert.ok(await page.js(`(() => {
    const input=document.querySelector('.unit-form input');
    input.value='';input.dispatchEvent(new Event('input'));
    return document.querySelector('[data-unit-total]').hidden;
  })()`));
  await page.click('.unit-form input');
  await page.type('7');
  for (const invalid of ['e3', '-4', '+', '1.5', '12abc', '1,2']) {
    await page.type(invalid);
    assert.equal(await page.js("document.querySelector('.unit-form input').value"), '7');
  }
  await page.click('.unit-form [data-unit-step="1"]', 820);
  const held = await page.js("document.querySelector('.unit-form input').valueAsNumber");
  assert.ok(held >= 15, held);
  await page.js('new Promise(resolve=>setTimeout(resolve,240))');
  assert.equal(await page.js("document.querySelector('.unit-form input').valueAsNumber"), held);
  await page.click('.unit-form [data-unit-step="-1"]', 740);
  assert.ok(await page.js("Number(document.querySelector('.unit-form input').value)") < held);
  assert.equal(await page.js('window.sent'), 0);
  for (const width of [320, 390, 768, 1024]) {
    await page.size(width, 740, width < 500);
    assert.ok(await page.js(`[...document.querySelectorAll('.unit-steps')].every(group => {
      const rects = [...group.children].map(node=>node.getBoundingClientRect());
      return group.querySelectorAll('button .icon').length === 3 && group.children[1].tagName === 'INPUT' &&
        rects.every((r,i) => r.height === rects[0].height && (!i || Math.abs(rects[i-1].right-r.left) < 1));
    })`));
    assert.ok(await page.js(`[...document.querySelectorAll('.unit-steps button')].every(button => button.scrollWidth <= button.clientWidth + 1 && button.getBoundingClientRect().right <= innerWidth)`));
  }
  assert.deepEqual(page.errors, []);
});

test('bulk rows reserve shared stock, block overspending and preserve priority', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(320, 740, true);
  await page.js(`(() => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css+read('src/styles/social.css'))};
    const texts = { ...${read('locales/en-US/social.json')}, 'forecast.resources_short':'Short', ...${read('locales/en-US/gameplay.json')}, ...${read('locales/en-US/refusals.json')}, ...${read('locales/en-US/tooltips.json')} };
    const t = (key, vars = {}) => texts[key].replace(/\\{(\\w+)\\}/g, (_, key) => vars[key]);
    const escapeHtml = String, numeric = n => Number(n || 0), language = 'en-US', signedOutHandlers = new Set();
    const formatNumber = String, formatCompact = String, art = { html: () => '<span class="art"></span>' };
    const icon = String, thingLink = String, costList = () => '', formatDuration = String;
    const $ = (s, root = document) => root.querySelector(s), $$ = (s, root = document) => [...root.querySelectorAll(s)];
    const resourceName = String;
    const feedback = (form, text) => $('.form-feedback', form).textContent = text;
    const priceLine = (cost, stock, units) => '<div data-wait=\"' + JSON.stringify({units}).replaceAll('"','&quot;') + '\"></div>';
    window.previews = window.sent = 0;
    const drawWait = () => window.previews++;
    ${read('src/client/tooltip.js')}
    ${shared}
    ${read('src/client/gameplay/bulk.js')}
    const STOCKS = ['metal','crystal','deuterium'], serverNow = () => 1, meta = () => false, whenLeft = () => {};
    const outlookFor = s => s, stockAt = (s,k) => s[k], shell = {refresh(){}}, notify = () => {};
    const sendOnce = async (_, body) => window.sent = body, withButtonLock = (_, task) => task();
    setOrderTiming({ok:true,value:{orderEndTime:true}});
    const options = new Map(['small_cargo','light_fighter'].map(key => [key, {shipType:key,metal:10,buildTimeSeconds:2,maxWaitingOrders:2}]));
    const context = {queue:[{shipType:'cruiser',status:'queued',count:1,delivered:0,completesInSeconds:60}]};
    window.expectedFinish = shortMoment(80.001);
    document.body.innerHTML = bulkTable([...options.keys()], options, new Map(), context, 'Ships');
    wireBulk(document, options, new Map(), context, {metal:100,crystal:0,deuterium:0,planet:9}, () => {});
  })()`);
  const result = await page.js(`(() => {
    const [a,b] = document.querySelectorAll('tbody tr'), submit = document.querySelector('button[type=submit]');
    a.querySelector('[data-unit-step="1"]').click();
    const max = b.querySelector('[data-most]').dataset.most;
    for (let i=0;i<6;i++) b.querySelector('[data-unit-step="1"]').click();
    const blocked = submit.disabled;
    b.querySelector('[data-most]').click();
    b.querySelector('[data-first]').click();
    const finish = document.querySelector('[data-total] [data-finish-seconds]');
    submit.click();
    return [max,blocked,window.sent,finish.dataset.finishSeconds,finish.dataset.finishUntil,finish.textContent === window.expectedFinish];
  })()`);
  assert.deepEqual(result, ['9',true,{planetId:9,items:[{shipType:'light_fighter',quantity:9},{shipType:'small_cargo',quantity:1}]},'20','60001',true]);
  for (const width of [320,390,768,1024]) {
    await page.size(width, 740, width < 500);
    assert.ok(await page.js('document.documentElement.scrollWidth <= innerWidth'));
  }
  assert.deepEqual(page.errors, []);
});
