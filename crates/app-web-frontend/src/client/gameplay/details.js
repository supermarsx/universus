
  // --- One window about a thing: building, technology, unit, officer, resource ---

  /** The part before the dash of a symbol: how a thing of that kind is described. */
  const THING_TEXTS = {
    b: aboutBuilding, t: aboutTech, u: aboutUnit, o: () => '', p: () => '',
    r: (key) => described(`gameplay.resource_about.${key}`)
  };
  /** `b-metal_mine` is a thing; `research` and `l-shield` are only signs. */
  const isThing = (symbol) => /^[btuorp]-/.test(symbol);

  /** The name of a thing as a button that opens its window. */
  const thingLink = (symbol, name) => (isThing(symbol)
    ? `<button type="button" class="thing-link" data-thing="${escapeHtml(symbol)}" aria-haspopup="dialog">${escapeHtml(name)}</button>`
    : escapeHtml(name));

  /** The parts of a card that are worth repeating. They have no ids and no controls. */
  const THING_FACTS = '.order-head > span, .facility-level > .level-chip, .requirements, .effects, .order-reason, .order-prices > .cost, .shop-card > .cost, .item-price, .money-list, .forecast-badge, .cosmetic-kind, [data-stock-left]';

  /**
   * The large picture once there is one, and until then the small design, only
   * as large as it is sharp. It is made here and not with the page, so nothing
   * is loaded for a window that nobody opens.
   */
  function thingPicture(symbol, { level = 0, place = null } = {}) {
    const key = symbol === 'r-darkMatter' ? 'dark_matter' : symbol.slice(2);
    return art.html(key, { size: 320, level, place, lazy: false, catalogue: /^[btu]-/.test(symbol) })
      || `<span class="thing-design">${icon(symbol[0] === 'r' ? key : symbol)}</span>`;
  }

  // Use the server quote for the purchase and the selected forecast for its effects.
  // A queued order can target a later level than the next row in the table.
  function orderSummary(source, pay) {
    const price = $('.cost', pay)?.cloneNode(true);
    if (!price) return '';
    $('.energy-mark', price)?.remove();
    const energy = $('.energy-mark button', pay)?.getAttribute('aria-label');
    const timing = $('.order-time [aria-description]', pay);
    const mode = timing?.getAttribute('aria-description');
    const total = $('[data-including-queue]', pay);
    const effects = $$('.forecast-badge, .research-benefits', source).map(node => {
      const copy = node.cloneNode(true);
      $('.sr-only', copy)?.classList.replace('sr-only', 'effect-name');
      return copy.outerHTML;
    }).join('');
    const title = t('gameplay.level', { level: numeric(pay.dataset.targetLevel) });
    return `<section class="order-summary">
      <h3>${escapeHtml(title)} · ${escapeHtml(t('gameplay.once'))}</h3>
      ${price.outerHTML}
      <p class="summary-wait" hidden></p>
      <p>${escapeHtml(t(total ? 'gameplay.with_queue' : 'gameplay.duration'))} <strong>${total?.outerHTML || escapeHtml(formatDuration(numeric(pay.dataset.duration)))}</strong></p>
      ${$('[data-queue-tail]', pay)?.outerHTML || ''}
      ${effects || energy ? `<h3>${escapeHtml(t('gameplay.upgraded'))}${mode ? ' · ' + escapeHtml(mode) : ''}</h3>
        ${effects}${energy ? `<p class="energy-impact">${escapeHtml(energy)}</p>` : ''}` : ''}
    </section>`;
  }

  function catalogueLevels(dialog, source, table, technology) {
    const levels = JSON.parse(table.dataset.levels);
    const current = Number(source.dataset.level);
    const titles = {
      metalPerHour: t('gameplay.levels.metalPerHour'), crystalPerHour: t('gameplay.levels.crystalPerHour'),
      deuteriumPerHour: t('gameplay.levels.deuteriumPerHour'), energyDemand: t('gameplay.levels.energyDemand'),
      energySupply: t('gameplay.levels.energySupply'), fusionFuelPerHour: t('gameplay.levels.fusionFuelPerHour'),
      storage: t('gameplay.levels.storage'), fields: t('gameplay.levels.fields'), slots: t('gameplay.levels.slots'),
      depotPerHour: t('gameplay.levels.depotPerHour'), speedMultiplier: t('gameplay.levels.speedMultiplier'),
      range: t('gameplay.levels.range'), cooldownSeconds: t('gameplay.levels.cooldownSeconds'),
      recoveryPercent: t('gameplay.levels.recoveryPercent')
    };
    const effects = Object.keys(titles).filter(key => levels.some(row => row.effects?.[key] != null));
    const value = (key, n) => {
      if (n == null) return '—';
      if (key === 'cooldownSeconds') return formatDuration(n);
      if (key === 'speedMultiplier') return '×' + n.toLocaleString(language);
      if (key === 'recoveryPercent') return n.toLocaleString(language) + '%';
      return formatNumber(n);
    };
    const target = Number($('.order-pay', source)?.dataset.targetLevel) || current + 1;
    const actions = [
      ['previous', t('gameplay.levels.previous'), '[data-demolish]'],
      ['current', t('gameplay.levels.current'), '[data-output]'],
      ['next', t('gameplay.levels.next'), technology ? '[data-research]' : '[data-build]']
    ];
    const rows = levels.map(({ level, cost, seconds, effects: values, benefits = [], changes = [] }) => {
      const step = level === target ? 2 : level === current ? 1 : level === current - 1 ? 0 : -1;
      const [state, label, selector] = actions[step] || [];
      const before = state === 'next' && levels.find(row => row.level === level - 1)?.effects;
      const result = key => {
        const n = values?.[key], prior = before?.[key];
        const shown = escapeHtml(value(key, n));
        if (n == null || prior == null || n === prior || state !== 'next') return shown;
        const difference = key === 'speedMultiplier' && prior > 0
          ? (Math.abs(n / prior - 1) * 100).toLocaleString(language, { maximumFractionDigits: 2 }) + '%'
          : key === 'recoveryPercent' ? Math.abs(n - prior).toLocaleString(language) + ' pp' : value(key, Math.abs(n - prior));
        return `${shown}<small class="level-change"><span class="sr-only">${escapeHtml(t('gameplay.change'))} </span>${n > prior ? '+' : '−'}${escapeHtml(difference)}</small>`;
      };
      const button = selector && $(selector, source);
      const symbol = state === 'previous' ? 'demolish' : state === 'current' ? 'adjust-output' : technology ? 'research' : 'upgrade';
      const action = button ? `<button type="button" class="secondary compact-button" data-level-action="${state}" aria-label="${escapeHtml(button.getAttribute('aria-label') || label)}">${icon(symbol)}</button>` : '';
      const benefitList = technology ? benefits.map((item, index) => {
        const gain = changes[index] ? `<small class="research-gain"><span class="sr-only">${escapeHtml(t('gameplay.change'))} </span>${escapeHtml(changes[index])}</small>` : '';
        return `<div>${escapeHtml(item)}${gain}</div>`;
      }).join('') : '';
      return `<tr${state ? ` data-step="${state}"` : ''}><th scope="row">${level}${label ? ` <small>${escapeHtml(label)}</small>` : ''}</th>
        ${technology ? `<td class="research-level-effects">${benefitList}</td>` : ''}
        <td>${level ? costList(cost) : '—'}</td><td>${seconds ? `<span class="order-time">${icon('clock')}${escapeHtml(formatDuration(seconds))}</span>` : '—'}</td>
        ${effects.map(key => `<td>${result(key)}</td>`).join('')}<td>${action}</td></tr>`;
    });
    const headings = [t('gameplay.levels.level'), ...(technology ? [t('gameplay.effects')] : []), t('gameplay.levels.cost'), t(technology ? 'gameplay.duration' : 'gameplay.levels.time'), ...effects.map(key => titles[key]), t('gameplay.levels.actions')];
    const note = technology ? ' ' + escapeHtml(researchLevelNote(source.dataset.card)) : '';
    dialog.classList.add('building-window');
    dialog.insertAdjacentHTML('beforeend', `<h3 id="levels-heading">${escapeHtml(t(technology ? 'gameplay.levels.technology' : 'gameplay.levels.title'))}</h3>
      <p class="field-hint">${escapeHtml(t('gameplay.steps'))}${note}</p>
      <div class="level-scroll" tabindex="0" role="region" aria-labelledby="levels-heading"><table${technology ? ' class="research-levels"' : ''}>
      <thead><tr>${headings.map(title => `<th scope="col">${escapeHtml(title)}</th>`).join('')}</tr></thead>
      <tbody>${rows.join('')}</tbody></table></div>${technology ? '' : `<p class="field-hint">${escapeHtml(t('gameplay.levels.potential'))}</p>`}`);
    const observer = new MutationObserver(sync);
    function sync() {
      // A live queue update can keep this card but change the quoted level.
      // An already open dialog must never order a different upgrade.
      const stale = current !== Number(source.dataset.level) ||
        target !== (Number($('.order-pay', source)?.dataset.targetLevel) || current + 1);
      const wait = $('.summary-wait', dialog);
      if (wait) {
        const mark = $('.order-wait [data-mark]', source);
        const reason = $('[data-shortfall]', source)?.textContent;
        wait.textContent = [reason, mark?.getAttribute('aria-label')].filter(Boolean).join(' · ');
        wait.hidden = !wait.textContent;
      }
      for (const [state, , selector] of actions) {
        const clone = $(`[data-level-action="${state}"]`, dialog);
        if (!clone) continue;
        const control = $(selector, source);
        const blocked = stale || !source.isConnected || !control || control.disabled || control.getAttribute('aria-disabled') === 'true' || control.dataset.pending === 'true';
        clone.setAttribute('aria-disabled', String(blocked));
        clone.toggleAttribute('data-tip-refused', blocked);
        const title = clone.getAttribute('aria-label');
        const warned = !blocked && control.hasAttribute('data-payment-warning');
        clone.toggleAttribute('data-payment-warning', warned);
        const reason = (blocked || warned) && control?.dataset.tip;
        clone.dataset.tip = reason && reason !== title ? title + ' · ' + reason : title;
        clone.onclick = () => {
          if (blocked || !source.isConnected || !control.isConnected) return;
          dialog.close();
          control.click();
        };
      }
    }
    sync();
    observer.observe(source, { attributes: true, childList: true, subtree: true, attributeFilter: ['data-level', 'aria-label', 'disabled', 'aria-disabled', 'data-pending', 'data-tip', 'data-payment-warning'] });
    dialog.addEventListener('close', () => observer.disconnect(), { once: true });
    const area = $('.level-scroll', dialog);
    const row = $('[data-step="current"]', area);
    if (row) area.scrollTop = row.offsetTop - (area.clientHeight - row.offsetHeight) / 2;
  }

  // Keep the live tree with its card. Build the reverse links only on demand.
  const buildingTrees = new WeakMap();
  function buildingUnlocks(nodes, key) {
    const dependents = new Map();
    for (const [id, node] of nodes) {
      for (const need of node.requirements) {
        const parent = ruleKey(need.id);
        if (!dependents.has(parent)) dependents.set(parent, []);
        dependents.get(parent).push({ id, node, need });
      }
    }
    const visited = new Set([key]);
    const pending = [key];
    const direct = [], later = [];
    for (const parent of pending) {
      for (const edge of dependents.get(parent) ?? []) {
        if (visited.has(edge.id)) continue;
        visited.add(edge.id);
        pending.push(edge.id);
        (parent === key ? direct : later).push(edge);
      }
    }
    direct.sort((a, b) => numeric(a.need.level) - numeric(b.need.level));
    return { direct, later };
  }

  function prerequisiteTable(requirements) {
    if (!requirements.length) return `<p class="field-hint">${escapeHtml(t('gameplay.research.no_needs'))}</p>`;
    const headers = ['prerequisite', 'levels.current', 'required_level'].map(key =>
      `<th scope="col">${escapeHtml(t('gameplay.' + key))}</th>`).join('');
    const rows = requirements.map(need => {
      const status = t(need.met ? 'gameplay.research.met' : 'gameplay.research.unmet');
      return `<tr><th scope="row"><a href="/research?for=${encodeURIComponent(ruleKey(need.id))}">${escapeHtml(requirementName(need))}</a></th>
        <td class="${need.met ? 'is-met' : 'is-missing'}"><span class="sr-only">${escapeHtml(status)} </span>${icon(need.met ? 'check' : 'lock')}${numeric(need.currentLevel)}</td>
        <td>${numeric(need.level)}</td></tr>`;
    }).join('');
    return `<table class="prerequisites"><thead><tr>${headers}</tr></thead><tbody>${rows}</tbody></table>`;
  }

  function showBuildingTree(dialog, nodes, key, focus) {
    if (nodes.get(key).requirements.length) $('.thing-facts .requirements', dialog)?.remove();
    const { direct, later } = buildingUnlocks(nodes, key);
    const section = (rows, label, immediate) => {
      if (!rows.length) return '';
      return `<details class="unlock-list${immediate ? '' : ' indirect'}"${immediate ? ' open' : ''}><summary>${escapeHtml(t(label))}<span>${rows.length}</span></summary><ul>${rows.map(({ id, node, need }) => {
        const ready = node.requirements.every(r => r.met);
        const level = immediate ? t('gameplay.level', { level: numeric(need.level) }) : requirementName(need) + ' ' + numeric(need.level);
        const status = t(ready ? 'gameplay.research.unlocked' : 'gameplay.locked');
        const title = nodeName(node) + ' · ' + status;
        const tip = tipCard({ title, text: node.requirements.map(requirementText) });
        return `<li><span>${escapeHtml(level)}</span><a href="/research?for=${encodeURIComponent(id)}">${escapeHtml(nodeName(node))}</a>
          <button type="button" class="tip-sign${ready ? ' is-met' : ''}" aria-label="${escapeHtml(title)}"${tip}>${icon(ready ? 'check' : 'lock')}</button></li>`;
      }).join('')}</ul></details>`;
    };
    dialog.insertAdjacentHTML('beforeend', `<h3 tabindex="-1" class="unlock-heading">${icon('tech-tree')}${escapeHtml(t('gameplay.research.tree'))}</h3>
      ${prerequisiteTable(nodes.get(key).requirements)}
      ${section(direct, 'gameplay.research.unlocks', true)}${section(later, 'gameplay.research.indirect', false)}
      <a class="tree-target" href="/research?for=${encodeURIComponent(key)}">${escapeHtml(t('gameplay.research.tree') + ' · ' + nodeName(nodes.get(key)))}</a>`);
    if (focus) {
      const heading = $('.unlock-heading', dialog);
      heading.focus({ preventScroll: true });
      heading.scrollIntoView({ block: 'start' });
    }
  }

  const unitDetails = new WeakMap();
  const combatFields = [['attack','spec.attack'], ['shield','spec.shield'], ['structure','spec.integrity']];
  const statIcons = {
    attack: 'm-attack', shield: 't-shielding_technology', structure: 'stat-hull',
    hull: 'stat-hp', speed: 'stat-speed', cargo: 'stat-cargo', fuel: 'stat-fuel'
  };
  function statLabel(field, key) {
    return `<span class="unit-stat">${icon(statIcons[field])}<span>${escapeHtml(t('gameplay.' + key))}</span></span>`;
  }
  const statNumber = value => numeric(value).toLocaleString(language, { maximumFractionDigits: 2 });

  // Mirror the combat engine's stopping probability of 1 / RF per shot.
  function rapidMatchups(option, catalog = []) {
    const label = key => escapeHtml(t(`gameplay.spec.${key}`));
    const against = option.stats.rapidFire || [];
    const incoming = catalog.flatMap(other => (other.stats?.rapidFire || [])
      .filter(row => ruleKey(row.shipType) === ruleKey(option.shipType))
      .map(row => ({ shipType: other.shipType, value: row.value })));
    const percent = new Intl.NumberFormat(language, { style: 'percent', maximumFractionDigits: 2 });
    const section = (key, entries) => {
      const rows = entries.filter(row => row.value > 1).sort((a,b) => b.value - a.value);
      if (!rows.length) return '';
      return `<details open class="rapid-table"><summary>${icon(key === 'against' ? 'rapid-out' : 'rapid-in')}${label(key)} · ${formatNumber(rows.length)}</summary>
        <table><thead><tr><th>${label('unit')}</th><th>${label('rapid')}</th><th>${label('again')}</th></tr></thead><tbody>
        ${rows.map(({shipType, value}) => `<tr><th scope="row"><span class="unit-stat">${simulatorImage(ruleKey(shipType))}<span>${escapeHtml(unitName(shipType))}</span></span></th><td>×${formatNumber(value)}</td><td class="modified">${percent.format(1 - 1 / value)}</td></tr>`).join('')}
        </tbody></table></details>`;
    };
    const tables = section('against', against) + section('incoming', incoming);
    return tables ? `<p class="field-hint">${label('rapidHint')}</p>${tables}` : `<p class="field-hint">${label('noRapid')}</p>`;
  }

  function showUnitSpecs(dialog, source) {
    const data = unitDetails.get(source);
    if (!data) return;
    dialog.classList.add('building-window', 'unit-window');
    if (data.profile) {
      $('.thing-facts .requirements', dialog)?.remove();
      return dialog.insertAdjacentHTML('beforeend', data.profile);
    }
    const { option, held } = data;
    const { stats, baseStats } = option;
    const fields = [...combatFields, ['hull','spec.hp']];
    if (stats.speed) fields.push(['speed','fleet.speed'], ['cargo','spec.cargo'], ['fuel','spec.fuelRate']);
    const label = key => escapeHtml(t(`gameplay.spec.${key}`));
    const rows = fields.map(([field, key]) => `<tr><th scope="row">${statLabel(field, key)}</th><td>${statNumber(baseStats[field])}</td><td${stats[field] !== baseStats[field] ? ' class="modified"' : ''}>${statNumber(stats[field])}</td></tr>`).join('');
    dialog.insertAdjacentHTML('beforeend', `<div class="unit-data">
      <section><h3>${label('specs')}${stats.speed ? '' : ' · ' + label('stationary')}</h3>
      <table><thead><tr><th></th><th>${label('base')}</th><th>${label('current')}</th></tr></thead><tbody>${rows}</tbody></table>
      ${data.output && !option.crawlerProgression ? `<dl class="unit-summary">${data.output}</dl>` : ''}
      ${rapidMatchups(option, data.options)}</section>
      <section><h3>${label('locations')}</h3><div data-inventory role="status">${escapeHtml(t('gameplay.loading'))}</div></section></div>`);
    if (option.crawlerProgression?.length && data.crawlerCount != null) {
      dialog.insertAdjacentHTML('beforeend', crawlerTable(option.crawlerProgression, data.crawlerCount, data.quantity));
    }
    const target = $('[data-inventory]', dialog);
    Promise.all([api('/api/planets'), api('/api/moons'), stats.speed ? api('/api/fleet') : []]).then(([planets, moons, fleets]) => {
      if (!dialog.isConnected) return;
      const entries = unitLocations(ruleKey(option.shipType), planets, moons, fleets, held);
      const total = entries.reduce((sum, entry) => sum + entry.count, 0);
      target.innerHTML = total ? `<ul>${entries.map(({ name, place, count }) => `<li><span><bdi>${escapeHtml(name)}</bdi><small>${escapeHtml(place)}</small></span><b>${formatNumber(count)}</b></li>`).join('')}</ul><strong>${label('owned')} <b>${formatNumber(total)}</b></strong>` : label('none');
    }).catch(error => { target.textContent = error.message; });
  }

  function unitLocations(key, planets, moons, fleets, held) {
    const entries = [];
    const add = (units, name, place) => {
      const count = new Map(presentUnits(units)).get(key);
      if (count) entries.push({ name, place, count });
    };
    for (const planet of planets) add(held(planet), planet.name, coordinates(planet));
    for (const moon of moons) add(held(moon), moon.name, t('page.moons') + ' · ' + coordinates(moon));
    for (const fleet of fleets.filter(isFlying)) {
      const path = [fleet.origin, fleet.destination];
      if (fleet.status === 'returning') path.reverse();
      add(fleet.units, missionName(fleet.mission) + ' · ' + fleetStatus(fleet.status), path.join(' → '));
    }
    return entries;
  }

  // The shop's summary includes the live sale, level and stock restrictions as
  // well as the example table. Only copy read-only facts, never action controls.
  function showShopDetails(dialog, source, portrait, about, specs) {
    dialog.classList.add('shop-details');
    const badges = $$('.order-head > span, .order-action .status-chip', source).map(node => node.outerHTML).join('');
    const order = source.querySelector('.order-action button:is([data-item], [data-cosmetic])');
    const available = () => order?.isConnected && !order.matches(':disabled, [aria-disabled="true"]');
    dialog.insertAdjacentHTML('beforeend', `<div class="shop-overview">${portrait}<div>
      <div class="shop-traits">${badges}</div>${about ? `<p>${escapeHtml(about)}</p>` : ''}</div></div>
      ${typeof skinPreview === 'function' ? skinPreview(source.dataset?.card) : ''}
      ${source.dataset?.card === 'neon-fleet-trail' ? '<progress class="neon-preview" aria-hidden="true" value="74" max="100"></progress>' : ''}
      ${specs.outerHTML}${available() ? `<button type="button" data-shop-continue>${escapeHtml(order.textContent)}</button>` : ''}`);
    if (typeof wireThemeSample === 'function') wireThemeSample(dialog, source.dataset?.card);
    // Reuse the live purchase handler, including its confirmation and balance
    // checks. If the catalogue changed, close without ordering an obsolete offer.
    dialog.querySelector('[data-shop-continue]')?.addEventListener('click', () => {
      dialog.close();
      if (available()) order.click();
    });
  }

  function openThing(button, focusTree = false) {
    const symbol = button.dataset.thing;
    const source = button.closest('.order-card, li, tr');
    const { level, planetType, moon } = source?.dataset ?? {};
    const portrait = /^[op]-/.test(symbol) && source ? $('.shop-art', source)?.outerHTML : '';
    const specs = portrait && source.querySelector?.('.shop-specs');
    const pay = source?.querySelector?.('.order-pay[data-target-level]');
    const summary = pay ? orderSummary(source, pay) : '';
    const facts = source && !specs ? $$(THING_FACTS, source).filter(node => !summary || !node.matches('.cost, .forecast-badge, .research-benefits')).map((node) => node.outerHTML).join('') : '';
    const about = THING_TEXTS[symbol[0]](symbol.slice(2)) || $('.order-about', source ?? document.createElement('p'))?.textContent || '';
    const kind = { t: 'tech', u: 'unit' }[symbol[0]];
    const mechanics = kind && described(`gameplay.${kind}_about.${ruleKey(symbol.slice(2))}`);
    const dialog = document.createElement('dialog');
    dialog.className = 'thing-window';
    dialog.setAttribute('aria-labelledby', 'thing-title');
    const heading = `<div class="dialog-heading"><h2 id="thing-title">${escapeHtml(button.textContent)}</h2><button type="button" class="tool" data-close autofocus aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></div>`;
    dialog.innerHTML = specs ? heading : heading + `${portrait || thingPicture(symbol, { level, place: { planetType, isMoon: moon === 'true' } })}${about ? `<p>${escapeHtml(about)}</p>` : ''}${mechanics && mechanics !== about ? `<p>${escapeHtml(mechanics)}</p>` : ''}${summary}${facts ? `<div class="thing-facts">${facts}</div>` : ''}`;
    document.body.append(dialog);
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    if (specs) showShopDetails(dialog, source, portrait, about, specs);
    openDialog(dialog);
    if (specs && dialog.querySelector('[data-ends]')) startCountdowns(dialog, () => dialog.close());
    const levels = /^[bt]-/.test(symbol) && source?.querySelector?.('[data-levels]');
    if (levels) catalogueLevels(dialog, source, levels, symbol.startsWith('t-'));
    if (symbol.startsWith('u-') && source) showUnitSpecs(dialog, source);
    const nodes = buildingTrees.get(source?.querySelector?.('[data-building-tree]'));
    if (nodes) showBuildingTree(dialog, nodes, symbol.slice(2), focusTree);
  }

  document.addEventListener('click', (event) => {
    if (event.target.closest?.('[data-storage-way] a')) return;
    const link = event.target.closest?.('a.facility-link');
    if (link) {
      // Moon tabs can change without rewriting an existing deep link. The
      // router ignores repeat addresses, so reselect that tab locally.
      if (link.pathname === '/moons' && link.search === window.location.search &&
          !event.button && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey) {
        const tab = document.getElementById('tab-' + new URL(link.href).searchParams.get('tab'));
        if (tab) {
          event.preventDefault();
          tab.focus();
          tab.click();
        }
      }
      return;
    }
    const button = event.target.closest?.('button[data-thing]');
    if (button) return openThing(button);
    // Keep one keyboard stop and return focus to the same card after closing.
    const tree = event.target.closest?.('button[data-building-tree]');
    if (tree) return openThing(tree.closest('.order-card').querySelector('[data-thing]'), true);
    const image = event.target.closest?.('.order-card > .art, .order-card > .order-icon, .unit-tiles > li > :first-child');
    const title = image?.parentElement.querySelector('button.thing-link[data-thing]');
    if (title) {
      title.focus({ preventScroll: true });
      openThing(title);
    }
  });
