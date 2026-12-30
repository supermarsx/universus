
  // --- Shipyard and defences --------------------------------------------------

  const loadShipyard = (root) => loadUnits(root, {
    show: [...FLYING, 'solar_satellite', 'excavator'], held: (planet) => planet.ships,
    title: () => t('gameplay.shipyard.ships'), empty: () => t('gameplay.shipyard.queue_empty'),
    action: () => ({ path: '/fleet', label: t('gameplay.overview.send_fleet') })
  });
  const loadDefences = (root) => loadUnits(root, {
    inventory: defenceInventory, show: DEFENCES, held: (planet) => planet.defences,
    title: () => t('gameplay.shipyard.defences'), empty: () => t('gameplay.shipyard.defence_queue_empty'),
    note: () => `<aside class="forecast-notice" data-silo-notice role="note">${icon('missiles')}
      <p>${escapeHtml(t('gameplay.shipyard.silo_note'))} <a href="/missiles">${escapeHtml(t('page.missiles'))}</a></p>
      <div><button type="button" class="secondary compact-button" data-dismiss="once">${escapeHtml(t('forecast.build.once'))}</button>
      ${meta('staff-view') ? '' : `<button type="button" class="link-button" data-dismiss="always">${escapeHtml(t('forecast.build.always'))}</button>`}</div></aside>`
  });

  function defenceInventory(held, options) {
    const keys = DEFENCES.filter(key => held.get(key) > 0);
    const count = keys.reduce((n, key) => n + held.get(key), 0);
    const metrics = keys.length ? [...combatFields, ['hull', 'spec.hp']] : [];
    const amount = value => Number.isFinite(value) ? statNumber(value) : '–';
    const rows = keys.map(key => {
      const quantity = held.get(key);
      const option = options.get(key);
      const breakdown = metrics.map(([field, label]) => {
        const base = option?.baseStats?.[field];
        const current = option?.stats?.[field];
        return [t('gameplay.' + label), `${amount(base)} → ${amount(current)} × ${formatNumber(quantity)} = ${amount(current * quantity)}`];
      });
      const tip = tipCard({ title: unitName(key), portrait: key, rows: breakdown,
        text: t('gameplay.spec.base') + ' → ' + t('gameplay.spec.current') + ' × ' + t('gameplay.spec.owned') });
      return `<li><button type="button" class="thing-link" data-thing="u-${key}" aria-haspopup="dialog"${tip}>${queuePortrait({ shipType: key })}<span>${escapeHtml(unitName(key))}</span><strong>${formatNumber(quantity)}</strong></button></li>`;
    });
    const totals = metrics.map(([field, name]) => {
      const parts = keys.map(key => held.get(key) * options.get(key)?.stats?.[field]);
      const total = parts.reduce((n, value) => n + value, 0);
      const tip = tipCard({ title: t('gameplay.' + name), rows: keys.map((key, index) => [unitName(key), amount(parts[index])]) });
      return `<div tabindex="0"${tip}><dt>${statLabel(field, name)}</dt><dd>${amount(total)}</dd></div>`;
    });
    return `<section class="panel defence-inventory">
      <div class="panel-heading"><h2>${escapeHtml(t('gameplay.shipyard.installed'))}</h2><span class="count-badge">${formatNumber(count)}</span></div>
      ${keys.length ? `<ul>${rows.join('')}</ul><dl class="unit-summary">${totals.join('')}</dl>` : emptyState(t('gameplay.shipyard.no_defences'))}
    </section>`;
  }

  function unitProduction(key, planet, count) {
    const row = (symbol, label, value) => `<div><dt>${icon(symbol)}${escapeHtml(t('gameplay.' + label))}</dt><dd>${escapeHtml(value)}</dd></div>`;
    if (key === 'solar_satellite' && Number.isFinite(planet.satelliteOutput)) {
      const each = formatNumber(planet.satelliteOutput);
      return `<div class="satellite-yield" tabindex="0"${tipText(t('gameplay.satellite_output') + ' · ' + each)}>
        <dt>${icon('energy')}${escapeHtml(t('gameplay.expected_energy'))}</dt>
        <dd><small data-yield-factors hidden></small><strong data-yield-total>+${each}</strong></dd></div>`;
    }
    if (key !== 'excavator' || !Number.isFinite(planet.crawlerCapacity)) return '';
    const active = Math.min(count, planet.crawlerCapacity);
    const next = Math.min(count + 1, planet.crawlerCapacity);
    const change = (factor, unit) => formatNumber(active * factor) + unit +
      (next > active ? ' → ' + formatNumber(next * factor) + unit : '');
    return row('u-excavator', 'crawler_sites', formatNumber(active) + ' / ' + formatNumber(planet.crawlerCapacity)) +
      row('metal', 'crawler_yield', change(planet.crawlerBonus, '%')) +
      row('energy', 'crawler_power', change(planet.crawlerEnergy, ''));
  }

  function wireSatelliteYield(card, each) {
    const input = $('.unit-form input', card);
    const total = $('[data-yield-total]', card);
    if (!input || !total) return;
    const factors = $('[data-yield-factors]', card);
    const update = () => {
      const n = Number(input.value);
      const quantity = Number.isSafeInteger(n) && n > 1 && n <= Number(input.max) ? n : 1;
      factors.hidden = quantity === 1;
      factors.textContent = factors.hidden ? '' : formatNumber(quantity) + ' × ' + formatNumber(each) + ' =';
      total.textContent = '+' + formatNumber(quantity * each);
    };
    input.addEventListener('input', update);
    update();
  }

  async function loadUnits(root, view) {
    const reload = () => loadUnits(root, view);
    const current = beginOrders(root);
    try {
      const { planet } = await chosenPlanet(root);
      const at = `/api/shipyard/${id(planet.id)}`;
      const [options, queue, tree, builds, preferences] = await Promise.all([
        api(`${at}/build-options?locked=true`), api(`${at}/queue`), api(`/api/research/tech-tree?planetId=${id(planet.id)}`),
        api(`/api/planets/${id(planet.id)}/build-queue`),
        view.note && !root.dataset.siloDismissed && captureApi('/api/themes/current')
      ]);
      if (!current()) return;
      const stock = stockOf(planet);
      const held = new Map(presentUnits(view.held(planet)));
      const byKey = new Map(options.map((option) => [ruleKey(option.shipType), option]));
      const nodes = new Map(tree.nodes.map((node) => [ruleKey(node.id), node]));
      const running = queue.find(isRunning);
      pageHead.fill({
        place: planet,
        running: running && { order: running, symbol: 'shipyard', text: t('gameplay.count_of', { amount: numeric(running.count), name: unitName(running.shipType) }), endsIn: running.completesInSeconds },
        facts: [levelFact(nodes, 'shipyard'), ['fleet', t('gameplay.overview.stationed'), formatNumber(sum(view.held(planet)))]].filter(Boolean),
        action: view.action?.()
      });
      const ready = view.show.filter((key) => byKey.get(key)?.available);
      const locked = view.show.filter((key) => byKey.get(key)?.available === false && nodes.has(key));
      const tabs = [['units', view.title()], ['bulk', t('social.bulk.title')]];
      const chosen = wantedTab(root, tabs);
      const orders = queuePanel({ title: t('gameplay.shipyard.queue'), empty: view.empty(), unitOrders: queue, items: queue.map(unitQueueItem) });
      orderBoard(root, planet.id, `
        ${view.inventory ? `<div class="play-top defence-board">${view.inventory(held, byKey)}${orders}</div>` : orders}
        ${preferences && preferences.value?.showSiloNotice !== false ? view.note() : ''}
        ${tabStrip(view.title(), tabs, chosen)}
        ${tabPanel('units', chosen, `        <section class="order-section"><h2>${escapeHtml(view.title())}</h2>${ready.length ? `<ul class="order-grid">${ready.map((key) => unitCard(byKey.get(key), stock, held.get(key) || 0, { queue, builds })).join('')}</ul>` : emptyState(t('gameplay.shipyard.nothing_open'))}</section>
        ${locked.length ? `<section class="order-section"><h2>${escapeHtml(t('gameplay.shipyard.locked'))}</h2><ul class="order-grid is-compact">${locked.map((key) => lockedCard(`u-${key}`, nodes.get(key), unitName(key), aboutUnit(key), byKey.get(key), stock)).join('')}</ul></section>` : ''}`)}
        ${tabPanel('bulk', chosen, bulkTable(ready, byKey, held, { queue, builds }, view.title()))}`);
      keepTab(root);
      wireBulk(root, byKey, held, { queue, builds }, stock, reload);
      const notice = $('[data-silo-notice]', root);
      if (notice) wireDismissibleNotice(notice, 'showSiloNotice', () => {
        root.dataset.siloDismissed = 'yes';
        notice.remove();
        const title = $('.order-section h2', root);
        title.tabIndex = -1;
        return title;
      });
      for (const card of $$('[data-card]', root)) {
        const option = byKey.get(card.dataset.card);
        if (!option?.stats) continue;
        const output = unitProduction(card.dataset.card, planet, held.get(card.dataset.card) || 0);
        unitDetails.set(card, { option, options, held: view.held, output });
        $('.order-about', card)?.insertAdjacentHTML('afterend', `<dl class="unit-summary">${combatFields.map(([field, name]) =>
          `<div><dt>${statLabel(field, name)}</dt><dd>${statNumber(option.stats[field])}</dd></div>`).join('')}${output}</dl>`);
      }
      const satellite = $('[data-card="solar_satellite"]', root);
      if (satellite) wireSatelliteYield(satellite, planet.satelliteOutput);
      wireUnitForms(root, options, (shipType, quantity) => sendOnce('/api/shipyard/build', { planetId: planet.id, shipType, quantity }), reload);
      wireCancel(root, (order) => `${at}/queue/${id(order)}/cancel`, reload);
      drawForecasts(root);
      startCountdowns(root, soon(reloadView));
      finishOrders(root);
      showWanted(root);
    } catch (error) { if (current()) failure(root, error, reload); }
  }
