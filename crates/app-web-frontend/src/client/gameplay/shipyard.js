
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

  function defenceInventory(held, options, from) {
    const types = from ? [...FLYING, 'solar_satellite', 'excavator'] : DEFENCES;
    const keys = types.filter(key => held.get(key) > 0);
    const count = keys.reduce((n, key) => n + held.get(key), 0);
    const metrics = keys.length && options.size ? [...combatFields, ['hull', 'spec.hp']] : [];
    if (from && metrics.length) metrics.push(['cargo', 'spec.cargo']);
    const amount = value => Number.isFinite(value) ? statNumber(value) : '–';
    const rows = keys.map(key => {
      const quantity = held.get(key);
      const option = options.get(key);
      const breakdown = metrics.filter(([field]) => field !== 'cargo' || FLYING.includes(key)).map(([field, label]) => {
        const base = option?.baseStats?.[field];
        const current = option?.stats?.[field];
        return [t('gameplay.' + label), `${amount(base)} → ${amount(current)} × ${formatNumber(quantity)} = ${amount(current * quantity)}`];
      });
      const tip = !breakdown.length ? '' : tipCard({ title: unitName(key), portrait: key, rows: breakdown,
        text: t('gameplay.spec.base') + ' → ' + t('gameplay.spec.current') + ' × ' + t('gameplay.spec.owned') });
      return `<li data-stationed="${key}"><button type="button" class="thing-link" data-thing="u-${key}" aria-haspopup="dialog"${tip}>${queuePortrait({ shipType: key })}<span>${escapeHtml(unitName(key))}</span><strong>${formatNumber(quantity)}</strong></button></li>`;
    });
    const totals = metrics.map(([field, name]) => {
      const contributors = field === 'cargo' ? keys.filter(key => FLYING.includes(key)) : keys;
      const parts = contributors.map(key => held.get(key) * options.get(key)?.stats?.[field]);
      const total = parts.reduce((n, value) => n + value, 0);
      const tip = tipCard({ title: t('gameplay.' + name), rows: contributors.map((key, index) => [unitName(key), amount(parts[index])]) });
      return `<div tabindex="0"${tip}><dt>${statLabel(field, name)}</dt><dd>${amount(total)}</dd></div>`;
    });
    const title = from ? t('gameplay.overview.stationed') : t('gameplay.shipyard.installed');
    const location = from ? ` · <bdi>${escapeHtml(from.name)}</bdi> ${escapeHtml(place(from))}` : '';
    return `<section class="panel defence-inventory">
      <div class="panel-heading"><h2>${escapeHtml(title)}${location}</h2><span class="count-badge">${formatNumber(count)}</span></div>
      ${keys.length ? `<ul>${rows.join('')}</ul><dl class="unit-summary">${totals.join('')}</dl>` : emptyState(from ? t('gameplay.fleet.no_ships') : t('gameplay.shipyard.no_defences'))}
    </section>`;
  }

  function unitSummary(key, stats) {
    const cargo = key === 'small_cargo' || key === 'large_cargo';
    return combatFields.map(([field, name]) => {
      if (cargo && field === 'attack') {
        return `<div class="cargo-capacity"><dt>${statLabel('cargo', 'spec.cargo')}</dt><dd>${stats.cargo == null ? '—' : statNumber(stats.cargo)}</dd></div>`;
      }
      return `<div><dt>${statLabel(field, name)}</dt><dd>${statNumber(stats[field])}</dd></div>`;
    }).join('');
  }

  function unitProduction(key, planet, count, quantity = 1) {
    if (key === 'solar_satellite' && Number.isFinite(planet.satelliteOutput)) {
      const each = formatNumber(planet.satelliteOutput);
      return `<div class="satellite-yield" tabindex="0"${tipText(t('gameplay.satellite_output') + ' · ' + each)}>
        <dt>${icon('energy')}${escapeHtml(t('gameplay.expected_energy'))}</dt>
        <dd><small data-yield-factors hidden></small><strong data-yield-total>+${each}</strong></dd></div>`;
    }
    if (key !== 'excavator') return '';
    const steps = planet.crawlerProgression;
    if (!steps?.length) return '';
    const limit = steps.length - 1;
    const current = steps[Math.min(count, limit)];
    const next = steps[Math.min(count + quantity, limit)];
    const idle = Math.max(0, count + quantity - limit);
    const lines = crawlerColumns().map(([k, title, symbol]) => {
      const label = t('gameplay.' + title);
      const before = crawlerValue(k,current);
      const after = crawlerValue(k,next) + (k === 'active' ? ' / ' + formatNumber(limit) : '');
      const bad = k === 'netEnergy' ? next[k] < 0 : next[k] < current[k];
      const hint = tipText(label + ' · ' + t('gameplay.levels.current') + ' ' + before +
        ' → ' + after + ' (+' + formatNumber(quantity) + ' ' + t('gameplay.unit.excavator') + ')');
      return forecastBadge(symbol, label, before, after, bad, hint, true);
    }).join('');
    return `<div class="order-line with-forecasts crawler-preview"><div class="order-effects">
      <span class="order-caption">${escapeHtml(t('gameplay.effects'))}</span><div class="effect-values">${lines}</div></div>
      ${idle ? `<small>${escapeHtml(t('gameplay.crawler_idle', {count: formatNumber(idle)}))}</small>` : ''}</div>`;
  }

  function crawlerColumns() {
    return [['active','crawler_sites'], ['bonus','crawler_yield'], ['power','crawler_power','energy'],
      ['netEnergy','crawler_net','energy'], ['metal','levels.metalPerHour','metal'],
      ['crystal','levels.crystalPerHour','crystal'], ['deuterium','levels.deuteriumPerHour','deuterium']];
  }

  function crawlerValue(key, row) {
    if (key === 'power') return formatNumber(Math.round(row.power * 10) / 10);
    if (key === 'bonus') return '+' + formatNumber(row.bonus) + '%';
    return formatNumber(row[key]);
  }

  function crawlerTable(steps, count, quantity) {
    const current = Math.min(count, steps.length - 1);
    const target = Math.min(count + quantity, steps.length - 1);
    const columns = crawlerColumns();
    const word = key => escapeHtml(t('gameplay.' + key));
    const headings = columns.map(([,label]) => `<th scope="col">${word(label)}</th>`).join('');
    const rows = steps.map(row => {
      const state = row.active === current ? 'current' : row.active === target ? 'target' : '';
      const tag = state === 'current' ? word('levels.current') : state === 'target' ? '+' + formatNumber(quantity) : '';
      const cells = columns.slice(1).map(([k]) => `<td class="${k === 'netEnergy' && row[k] < 0 ? 'crawler-loss' : ''}">${crawlerValue(k,row)}</td>`).join('');
      return `<tr class="${state}"><th scope="row">${formatNumber(row.active)} <small>${tag}</small></th>${cells}</tr>`;
    }).join('');
    return `<section class="crawler-steps"><h3>${word('crawler_title')}</h3>
      <p class="field-hint">${word('crawler_help')}</p>
      <div role="region" aria-label="${word('crawler_title')}" tabindex="0"><table><thead><tr>${headings}</tr></thead><tbody>${rows}</tbody></table></div></section>`;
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

  function scrapPanel(planet, stock, percent) {
    const choices = stock.map(([key, count]) => `<option value="${escapeHtml(key)}">${escapeHtml(t('gameplay.count_of', {amount:formatNumber(count),name:unitName(key)}))}</option>`).join('');
    return `<section class="panel scrap-merchant">
      <div class="panel-heading"><h2>${escapeHtml(t('gameplay.scrap.title'))}</h2><strong>${escapeHtml(planet.name)} · ${escapeHtml(place(planet))}</strong></div>
      <p>${escapeHtml(t('gameplay.scrap.about',{percent}))}</p>
      <form method="post">
        <div class="field"><label for="scrap-unit">${escapeHtml(t('gameplay.spec.unit'))}</label><select id="scrap-unit" name="unit">${choices}</select></div>
        <div class="field"><label for="scrap-count">${escapeHtml(t('gameplay.scrap.quantity'))}</label><input id="scrap-count" name="quantity" type="number" step="1" min="1" required value="1"></div>
        <button type="submit" class="secondary">${escapeHtml(t('gameplay.scrap.quote'))}</button>
        <p class="form-feedback" role="status"></p>
      </form></section>`;
  }

  function wireScrap(root, planet, stock, reload) {
    const form = $('.scrap-merchant form', root);
    if (!form) return;
    const {unit, quantity} = form.elements;
    const button = $('button[type="submit"]', form);
    const update = () => {
      quantity.max = Math.min(1000000000, stock.get(unit.value) || 0);
      if (Number(quantity.value) > Number(quantity.max)) quantity.value = quantity.max;
      feedback(form, '');
    };
    update();
    unit.addEventListener('change', update);
    quantity.addEventListener('input', () => feedback(form, ''));
    form.addEventListener('submit', event => {
      event.preventDefault();
      if (!form.reportValidity() || meta('staff-view')) return;
      const request = {unit: unit.value, quantity: Number(quantity.value)};
      const path = `/api/planets/${id(planet.id)}/scrap`;
      withButtonLock(button, async () => {
        unit.disabled = quantity.disabled = true;
        try {
          const quote = await send(`${path}/quote`, request);
          if (!form.isConnected) return;
          const amounts = amountsText(Object.fromEntries(Object.entries(quote.refund).filter(([,n]) => n > 0)));
          feedback(form, t('gameplay.scrap.return', {amounts}));
          if (!quote.fits) {
            feedback(form, t('gameplay.scrap.storage', {amounts}), true);
            return;
          }
          const units = t('gameplay.count_of', {amount:formatNumber(request.quantity),name:unitName(request.unit)});
          if (!await confirmAction({
            title: t('gameplay.scrap.confirm', {units,planet:planet.name}),
            text: t('gameplay.scrap.warning', {percent:quote.percent, amounts}),
            confirm: t('gameplay.scrap.action'), danger:true
          }) || !form.isConnected) return;
          await sendOnce(path, {...request,expectedOwned:quote.owned,percent:quote.percent});
          notify({tone:'good', id:'order',text:t('gameplay.scrap.done',{units,amounts})});
          quantity.value = '1';
          shell.refresh();
          if (root.isConnected && root._orderSite === planet.id) await reload();
        } catch (error) {
          const message = error.code === 'scrap_changed' ? t('gameplay.scrap.changed')
            : error.code === 'scrap_storage' ? t('gameplay.scrap.full')
            : error.code === 'scrap_disabled' ? t('gameplay.scrap.disabled') : error.message;
          if (form.isConnected) feedback(form, message, true);
          else notify({tone:'danger',id:'order',text:message});
        } finally { unit.disabled = quantity.disabled = false; }
      });
    });
  }

  async function loadUnits(root, view) {
    const reload = () => loadUnits(root, view);
    const current = beginOrders(root);
    try {
      const { planet } = await chosenPlanet(root);
      const at = `/api/shipyard/${id(planet.id)}`;
      const held = new Map(presentUnits(view.held(planet)));
      const scrapStock = [...held].filter(([key]) => view.show.includes(key));
      const [options, queue, tree, builds, preferences, merchant] = await Promise.all([
        api(`${at}/build-options?locked=true`), api(`${at}/queue`), api(`/api/research/tech-tree?planetId=${id(planet.id)}`),
        api(`/api/planets/${id(planet.id)}/build-queue`),
        captureApi('/api/themes/current'),
        scrapStock.length && !meta('staff-view') && captureApi(`/api/planets/${id(planet.id)}/scrap`)
      ]);
      if (!current()) return;
      setOrderTiming(preferences);
      const stock = stockOf(planet);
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
      const percent = merchant?.value?.percent;
      if (percent > 0) tabs.push(['scrap', t('gameplay.scrap.title')]);
      const chosen = wantedTab(root, tabs);
      const orders = queuePanel({ title: t('gameplay.shipyard.queue'), empty: view.empty(), unitOrders: queue, items: queue.map(unitQueueItem) });
      orderBoard(root, planet.id, `
        ${view.inventory ? `<div class="play-top defence-board">${view.inventory(held, byKey)}${orders}</div>` : orders}
        ${view.note && !root.dataset.siloDismissed && preferences.value?.showSiloNotice !== false ? view.note() : ''}
        ${tabStrip(view.title(), tabs, chosen)}
        ${tabPanel('units', chosen, `        <section class="order-section"><h2>${escapeHtml(view.title())}</h2>${ready.length ? `<ul class="order-grid">${ready.map((key) => unitCard(byKey.get(key), stock, held.get(key) || 0, { queue, builds })).join('')}</ul>` : emptyState(t('gameplay.shipyard.nothing_open'))}</section>
        ${locked.length ? `<section class="order-section"><h2>${escapeHtml(t('gameplay.shipyard.locked'))}</h2><ul class="order-grid is-compact">${locked.map((key) => lockedCard(`u-${key}`, nodes.get(key), unitName(key), aboutUnit(key), byKey.get(key), stock)).join('')}</ul></section>` : ''}`)}
        ${tabPanel('bulk', chosen, bulkTable(ready, byKey, held, { queue, builds }, view.title()))}
        ${percent > 0 ? tabPanel('scrap', chosen, scrapPanel(planet, scrapStock, percent)) : ''}`);
      keepTab(root);
      if (percent > 0) wireScrap(root, planet, held, reload);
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
        const count = held.get(card.dataset.card) || 0;
        const output = unitProduction(card.dataset.card, option.crawlerProgression ? option : planet, count);
        const data = { option, options, held: view.held, output };
        unitDetails.set(card, data);
        $('.order-about', card)?.insertAdjacentHTML('afterend', `<dl class="unit-summary">${unitSummary(card.dataset.card, option.stats)}${option.crawlerProgression ? '' : output}</dl>`);
        if (option.crawlerProgression?.length && output) {
          const payment = $('.order-pay', card);
          if (payment) payment.insertAdjacentHTML('beforeend', output);
          else $('.unit-summary', card).insertAdjacentHTML('afterend', output);
          const input = $('.unit-form input', card);
          data.crawlerCount = count;
          data.quantity = 1;
          const refresh = () => {
            const n = Number(input.value);
            data.quantity = Number.isSafeInteger(n) && n > 0 && n <= Number(input.max) ? n : 1;
            data.output = unitProduction('excavator', option, count, data.quantity);
            $('.crawler-preview', card).outerHTML = data.output;
          };
          input?.addEventListener('input', refresh);
          if (input?.value) refresh();
        }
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
