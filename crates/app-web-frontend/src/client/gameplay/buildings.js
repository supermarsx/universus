
  // --- Buildings ------------------------------------------------------------

  const BUILDING_GROUPS = [
    [() => t('gameplay.buildings.resources'), ['metal_mine', 'crystal_mine', 'deuterium_synthesizer', 'solar_plant', 'fusion_reactor', 'metal_storage', 'crystal_storage', 'deuterium_tank']],
    [() => t('gameplay.buildings.facilities'), null]
  ];

  async function loadBuildings(root) {
    const reload = () => loadBuildings(root);
    const current = beginOrders(root);
    try {
      const { planet } = await chosenPlanet(root);
      const at = `/api/planets/${id(planet.id)}`;
      const readOnly = meta('staff-view');
      const [catalog, queue, tree, about, settings, vacation, timing] = await Promise.all([
        api(`${at}/buildings`), api(`${at}/build-queue`), api(`/api/research/tech-tree?planetId=${id(planet.id)}`), captureApi(`${at}/energy`),
        !readOnly && captureApi(`${at}/production-settings`), !readOnly && captureApi('/api/account/vacation'), captureApi('/api/themes/current')
      ]);
      const visible = builtOutputs(planet);
      const output = settings.ok && visible.length ? { visible, values: settings.value, paused: !vacation.ok || vacation.value.active } : null;
      // The page is of use without it, too.
      const energy = about.ok ? about.value : null;
      const plan = buildingPlan(queue, timing);
      if (!current()) return;
      setOrderTiming(timing);
      const running = queue.find(isRunning);
      const demolishing = queue.some((order) => order.isDemolition);
      pageHead.fill({
        place: planet,
        running: running && { order: running, symbol: 'buildings', text: buildingOrderTitle(running), endsIn: running.finishesInSeconds },
        facts: [
          // The fields have a card of their own below.
          ...(running ? [] : [['buildings', t('gameplay.buildings.queue'), t('gameplay.idle')]]),
          ...(energy ? [['energy', RESOURCE_LABELS.energy(), signed(energy.net)]] : [])
        ]
      });
      const nodes = new Map(tree.nodes.map((node) => [ruleKey(node.id), node]));
      const stock = stockOf(planet);
      const listed = BUILDING_GROUPS[0][1];
      const full = numeric(planet.fieldsUsed) >= numeric(planet.fieldsMax);
      orderBoard(root, planet.id, `
        ${energy ? energyStrip(shortageIn(energy), energyWays(energy.ways, stock)) : ''}
        <div class="play-top${output ? ' building-summary' : ''}">${queuePanel({
          title: t('gameplay.buildings.queue'), empty: t('gameplay.buildings.queue_empty'),
          limit: catalog[0]?.queueLimit, bonus: catalog[0]?.queueBonus, items: queue.map(buildingQueueItem)
        })}
        ${output ? buildingProduction(output) : ''}
        <section class="panel fields-panel${full ? ' is-full' : ''}"><h2>${escapeHtml(t('gameplay.overview.fields'))}</h2><p class="big-number">${escapeHtml(t('gameplay.of', { amount: numeric(planet.fieldsUsed), total: numeric(planet.fieldsMax) }))}${fieldShare(planet)}</p><progress max="${numeric(planet.fieldsMax)}" value="${numeric(planet.fieldsUsed)}" aria-label="${escapeHtml(t('gameplay.overview.fields'))}"></progress><p class="field-hint">${escapeHtml(full ? t('gameplay.buildings.fields_full') : t('gameplay.buildings.fields_text'))}</p></section></div>
        ${forecastMode(plan, root)}
        ${BUILDING_GROUPS.map(([title, keys]) => `<section class="order-section"><h2>${escapeHtml(title())}</h2><ul class="order-grid">${catalog.filter((item) => (keys ? keys.includes(ruleKey(item.buildingType)) : !listed.includes(ruleKey(item.buildingType)))).map((item) => buildingCard(item, stock, { nodes, energy, output, plan, queueSize: queue.length, busy: queue.length > 0, demolishing })).join('')}</ul></section>`).join('')}`);
      wireCatalogueTrees(root, nodes);
      $$('[data-output]', root).forEach(button => button.addEventListener('click', () =>
        withButtonLock(button, () => openProduction(planet, button, button.dataset.output))));
      wireOrder(root, '[data-build]', async (button) => {
        const answer = await sendOnce(`${at}/build`, { buildingType: button.dataset.build }, button.getAttribute('aria-label'));
        const values = { name: buildingName(answer.buildingType), level: numeric(answer.levelTarget), time: formatDuration(answer.finishesInSeconds) };
        return answer.status === 'waiting' ? t('gameplay.buildings.waits', values) : t('gameplay.buildings.started', values);
      }, reload);
      wireForecastNotice(root);
      wireDemolition(root, at, planet, reload);
      wireCancel(root, (order) => `${at}/build-queue/${id(order)}/cancel`, reload);
      drawForecasts(root);
      startCountdowns(root, soon(reloadView));
      finishOrders(root);
      showWanted(root);
      showEnergy(root);
    } catch (error) { if (current()) failure(root, error, reload); }
  }

  // The server projects each order with the previous payments, level changes,
  // production and storage caps applied. Never extrapolate a skipped payment.
  function queueStockEstimate(estimate, title) {
    if (!estimate) return '';
    const { status, before, cost, after, completion, shortfall, paid } = estimate;
    if (status === 'skipped') return `<small class="queue-projection is-short">${icon('warning')}${escapeHtml(t('gameplay.queue.skipped'))}</small>`;
    const active = status === 'active';
    const short = status === 'short';
    const showAfter = !active && !short && after != null;
    const stock = active ? completion : showAfter ? after : before;
    if (!stock) return '';
    const rows = [];
    const amounts = (values, names = STOCKS, format = formatNumber) =>
      names.map(name => `${RESOURCE_LABELS[name]()} ${format(values[name])}`).join(' · ');
    const when = (label, seconds) => seconds == null ? label : `${label} · ${shortMoment(serverNow() / 1000 + numeric(seconds))}`;
    const label = active ? t('gameplay.queue.finish') : showAfter ? t('gameplay.queue.after') : t('gameplay.queue.start');
    const missing = [...STOCKS, 'energy'].filter(name => shortfall?.[name] > 0);
    const shortage = short ? `${t('gameplay.queue.missing')} · ${amounts(shortfall, missing)}` : '';
    if (short) rows.push([t('gameplay.queue.missing'), amounts(shortfall, missing), 'queue-values danger']);
    if (before) rows.push([when(t('gameplay.queue.start'), estimate.startsInSeconds), amounts(before), 'queue-values']);
    if (cost) rows.push([paid ? t('gameplay.queue.paid') : t('gameplay.levels.cost'), amounts(cost), 'queue-values']);
    if (!short && after) rows.push([t('gameplay.queue.after'), amounts(after), 'queue-values']);
    if (!short && after && completion) {
      // Net stock movement during this interval includes reactor fuel and
      // storage caps. Never manufacture a rate or an active order's baseline.
      const delta = Object.fromEntries(STOCKS.map(key => [key, numeric(completion[key]) - numeric(after[key])]));
      rows.push([t('gameplay.queue.change'), amounts(delta, STOCKS, signed), 'queue-values']);
    }
    if (!short && completion) rows.push([when(t('gameplay.queue.finish'), estimate.finishesInSeconds), amounts(completion), 'queue-values total']);
    const hint = tipCard({ title, icon: short ? 'warning' : 'clock', rows, note: t('gameplay.queue.assumption') });
    const detail = [title, label, amounts(stock), shortage].filter(Boolean).join(' · ');
    const figures = STOCKS.map(name => {
      const amount = formatCompact(stock[name]);
      const shown = amount.length > 8 ? new Intl.NumberFormat(language, { notation: 'scientific', maximumSignificantDigits: 2 }).format(stock[name]) : amount;
      return `<span class="resource-${name}${shortfall?.[name] > 0 ? ' is-short' : ''}">${icon(name)}${escapeHtml(shown)}</span>`;
    }).join('');
    return `<span class="queue-projection"><button type="button" class="tip-word queue-stock${short ? ' is-short' : ''}" aria-label="${escapeHtml(detail)}"${hint}><span>${short ? icon('warning') : '≈'}<span>${escapeHtml(label)}</span></span>${figures}</button></span>`;
  }

  function buildingQueueItem(order) {
    const title = buildingOrderTitle(order);
    return {
      order, title,
      detail: order.isDemolition ? t('gameplay.buildings.keep_level')
        : isRunning(order) ? t('gameplay.buildings.building') : t('gameplay.buildings.pays_later'),
      remaining: isRunning(order) ? order.finishesInSeconds : null, total: order.finishesInSeconds,
      estimate: queueStockEstimate(order.resourceEstimate, title),
      action: cancelButton(order.queueId ?? order.orderId, title, order.isDemolition)
    };
  }

  function buildingProduction(output) {
    const percent = new Intl.NumberFormat(language, { style: 'percent' });
    const producers = output.visible.map(field => {
      const satellite = field === 'solarSatellite';
      const name = satellite ? unitName(field) : buildingName(field);
      return `<div><dt>${icon((satellite ? 'u-' : 'b-') + ruleKey(field))}${escapeHtml(name)}</dt><dd>${escapeHtml(percent.format((output.values[field] ?? 100) / 100))}</dd></div>`;
    });
    return `<section class="panel production-summary"><h2>${escapeHtml(t('gameplay.production.title'))}</h2><dl>${producers.join('')}</dl>
      <button type="button" class="secondary compact-button" data-output="" aria-haspopup="dialog"${output.paused ? ' disabled' : ''}>${icon('adjust-output')}${escapeHtml(t('gameplay.production.adjust'))}</button></section>`;
  }

  function buildingOutput(key, name, output) {
    const field = OUTPUT_KEYS.find(value => ruleKey(value) === key);
    if (!field || !output.visible.includes(field)) return '';
    const percent = new Intl.NumberFormat(language, { style: 'percent' }).format((output.values[field] ?? 100) / 100);
    const label = t('gameplay.production.adjust') + ' · ' + percent;
    return `<button class="secondary" type="button" data-output="${field}" aria-haspopup="dialog" aria-label="${escapeHtml(label + ' · ' + name)}"${tipText(label)}${output.paused ? ' disabled' : ''}>${icon('adjust-output')}</button>`;
  }

  function catalogueInfo(rows, node, name, level) {
    const levels = rows?.length ? `<template data-levels="${escapeHtml(JSON.stringify(rows))}"></template>` : '';
    const tree = node ? `<button type="button" class="tool building-tree" data-building-tree aria-haspopup="dialog" aria-label="${escapeHtml(t('gameplay.research.tree') + ' · ' + name)}"${tipText(t('gameplay.research.tree'))}>${icon('tech-tree')}</button>` : '';
    return { levels, badge: levelChip(level), tree };
  }

  function wireCatalogueTrees(root, nodes) {
    $$('[data-building-tree]', root).forEach(button => buildingTrees.set(button, nodes));
  }

  // The server already includes every preceding order in each finish time.
  // Never sum the waits, and never forecast a prohibited order during demolition.
  function buildingPlan(queue, preferences) {
    if (!queue.length || queue.some(row => row.isDemolition || row.status === 'paused')) return null;
    const until = serverNow() + Math.max(...queue.map(row => numeric(row.finishesInSeconds)), 0) * 1000;
    const look = preferences.ok ? preferences.value : {};
    const completion = queue.at(-1)?.resourceEstimate?.completion;
    return { until, completion, queued: look.queueForecasts !== false, compare: look.compareForecasts !== false, showNotice: look.showForecastNotice !== false };
  }

  function forecastMode(plan, root) {
    if (!plan) return '';
    const label = plan.queued ? t('forecast.build.with') : t('forecast.build.without');
    const readOnly = meta('staff-view');
    const mode = `${icon('clock')}${escapeHtml(label)}`;
    const indicator = readOnly ? `<span class="forecast-mode" tabindex="-1">${mode}</span>`
      : `<a class="forecast-mode" href="/account/appearance#building-forecasts"${tipText(t('shell.settings'))}>${mode}${icon('adjust-output')}</a>`;
    if (!plan.showNotice || root.dataset.forecastDismissed) return indicator;
    return `<aside class="forecast-notice" data-forecast-notice role="note">${indicator}
      <p>${escapeHtml(t('forecast.build.assumption'))}</p>
      <div><button type="button" class="secondary compact-button" data-dismiss="once">${escapeHtml(t('forecast.build.once'))}</button>
      ${readOnly ? '' : `<button type="button" class="link-button" data-dismiss="always">${escapeHtml(t('forecast.build.always'))}</button>`}</div></aside>`;
  }

  function wireForecastNotice(root) {
    const notice = $('[data-forecast-notice]', root);
    wireDismissibleNotice(notice, 'showForecastNotice', () => {
      root.dataset.forecastDismissed = 'yes';
      const indicator = $('.forecast-mode', notice);
      notice.replaceWith(indicator);
      return indicator;
    });
  }

  function wireDismissibleNotice(notice, setting, remove) {
    if (!notice) return;
    const once = $('[data-dismiss="once"]', notice);
    const always = $('[data-dismiss="always"]', notice);
    const dismiss = () => {
      const focused = notice.contains(document.activeElement);
      const target = remove();
      if (focused) target?.focus({ preventScroll: true });
    };
    once.addEventListener('click', dismiss);
    always?.addEventListener('click', () => withButtonLock(always, async () => {
      once.disabled = true;
      try {
        await api('/api/themes/user/preferences', { method: 'PUT', body: jsonBody({ [setting]: false }) });
        if (notice.isConnected) dismiss();
      } catch (error) {
        once.disabled = false;
        notify({ tone: 'danger', id: 'account', text: error.message });
      }
    }));
  }

  function buildingFigures(key, energy) {
    const next = energy?.nextLevels.find(row => row.building === key);
    const mine = energy?.mines.find(row => row.building === key);
    const figures = [];
    if (next?.gain != null && MINE_OF[key]) {
      const rate = numeric(mine?.perHour ?? 0);
      const resource = MINE_OF[key];
      figures.push([resource, t('forecast.mine.now', { name: RESOURCE_LABELS[resource]() }), formatNumber(Math.round(rate)), formatNumber(Math.round(rate + numeric(next.gain)))]);
    }
    const power = key === 'solar_plant' || key === 'fusion_reactor';
    const showEnergy = power ? Number.isFinite(energy?.net) && Number.isFinite(next?.net)
      : next && numeric(next.net) !== numeric(energy.net);
    if (showEnergy) {
      const detail = power ? powerChange(energy.net, next.net) : '';
      figures.push(['energy', RESOURCE_LABELS.energy(), signed(energy.net), signed(next.net), numeric(next.net) < 0, detail]);
    }
    return figures;
  }

  // The unqueued level is illustrative. The price row and action always refer
  // to the level the server would actually enqueue, even in comparison mode.
  function buildingEstimates(item, key, energy, plan) {
    const queued = energy?.afterQueue;
    const current = queued ? { ...energy, nextLevels: queued.withoutQueue } : energy;
    const level = numeric(item.currentLevel) + 1;
    const first = item.levels?.find(row => numeric(row.level) === level);
    const scenario = (withQueue) => {
      const outlook = withQueue ? queued ?? energy : current;
      const direct = !withQueue && first;
      return {
        label: withQueue ? t('forecast.build.with') : t('forecast.build.without'),
        level: direct ? level : numeric(item.nextLevel), until: withQueue ? plan.until : 0,
        cost: direct ? first.cost : priceOf(item.quote),
        seconds: numeric(direct ? first.seconds : item.quote.timeSeconds),
        figures: buildingFigures(key, outlook)
      };
    };
    const selected = scenario(plan.queued);
    const scenarios = plan.compare ? [selected, scenario(!plan.queued)] : [selected];
    const hint = orderTip({ title: buildingName(key), symbol: `b-${key}`, scenarios });
    // The clock describes the actual order, even when comparing unqueued output.
    const value = showOrderEndTime() ? orderFinishMarkup(item.quote.timeSeconds, plan.until)
      : plan.until > 0 && orderDurationMode === 'total' ? totalTimeMarkup(item.quote.timeSeconds, plan.until)
      : escapeHtml(formatDuration(item.quote.timeSeconds));
    const time = `<span class="order-time">${icon('clock')}<button type="button" class="tip-word" aria-description="${escapeHtml(selected.label)}"${hint}>${value}</button></span>`;
    return { outlook: plan.queued ? queued ?? energy : current, figures: selected.figures, hint, time };
  }

  function forecastBadge(resource, label, before, after, deficit = false, hint = '', showLabel = false) {
    const values = `${before} → ${after}`;
    return `<button type="button" class="forecast-badge${deficit ? ' is-deficit' : ''}"${hint || tipText(`${label} · ${values}`)}>${resource ? icon(resource) : ''}<span class="${showLabel ? 'forecast-label' : 'sr-only'}">${escapeHtml(label)}</span><span>${escapeHtml(values)}</span></button>`;
  }

  // Compare effective balances so the output sliders and fuel limits still apply.
  function powerChange(before, after) {
    const gain = t('gameplay.power_change', {amount:signed(after - before)});
    const balance = after < 0 ? t('gameplay.power_short', {amount:formatNumber(-after)})
      : after > 0 ? t('gameplay.power_spare', {amount:formatNumber(after)}) : t('gameplay.power_even');
    return gain + ' · ' + balance;
  }

  function buildingEffectBadges(figures, hint) {
    return figures.map(([resource, label, before, after, deficit, detail]) => {
      const tip = hint || (detail && tipText(`${t('gameplay.crawler_net')} · ${before} → ${after} · ${detail}`));
      return forecastBadge(resource, label, before, after, deficit, tip);
    }).join('');
  }

  // Match the time forecast's level. Queued upgrades start at the level
  // immediately preceding the quoted target, not at today's smaller store.
  function improvementBadge(item, key, plan) {
    if (!item.levels?.length) return '';
    const current = numeric(item.currentLevel);
    const target = plan?.queued === false ? current + 1 : numeric(item.nextLevel);
    const effects = level => item.levels.find(row => numeric(row.level) === level)?.effects;
    const start = effects(target - 1);
    const end = effects(target);
    if (target <= current || !start || !end) return '';
    const symbols = {
      storage: { metal_storage: 'metal', crystal_storage: 'crystal', deuterium_tank: 'deuterium' }[key],
      speedMultiplier: { robotics_factory: 'buildings', nanite_factory: 'clock', research_lab: 'research', shipyard: 'shipyard' }[key],
      fields: 'fields', slots: 'missiles', depotPerHour: 'deuterium', recoveryPercent: 'shipyard',
      range: 'info', cooldownSeconds: 'clock'
    };
    const effect = Object.keys(symbols).find(k => symbols[k] && Number.isFinite(start[k]) && Number.isFinite(end[k]));
    if (!effect || start[effect] === end[effect]) return '';
    const before = start[effect], after = end[effect];
    const speed = effect === 'speedMultiplier';
    const storage = effect === 'storage';
    const cooldown = effect === 'cooldownSeconds';
    const label = t('gameplay.levels.' + effect);
    const title = buildingName(key);
    const value = n => {
      if (cooldown) return n ? formatDuration(n) : '—';
      if (effect === 'recoveryPercent') return n.toLocaleString(language) + '%';
      return (speed ? '×' : '') + formatNumber(n);
    };
    const rows = [
      [t('gameplay.level', { level: target - 1 }), value(before)],
      [t('gameplay.level', { level: target }), value(after)]
    ];
    if (speed && before > 0) {
      const percent = new Intl.NumberFormat(language, { style: 'percent', maximumFractionDigits: 2, signDisplay: 'always' });
      rows.push([label, percent.format(after / before - 1), 'total']);
    } else if (!cooldown && effect !== 'recoveryPercent') {
      rows.push([label, signed(after - before), 'total']);
    }
    const description = [title, ...rows.map(([name, amount]) => name + ' ' + amount)].join(' · ');
    const hint = tipCard({ title, icon: symbols[effect], text: storage ? '' : aboutBuilding(key), rows });
    const display = storage ? formatCompact : value;
    const prefix = storage ? '' : label + ' ';
    return `<button type="button" class="forecast-badge" aria-label="${escapeHtml(description)}"${hint}>${icon(symbols[effect])}${storage ? `<span class="sr-only">${escapeHtml(label)}</span>` : ''}<span>${escapeHtml(prefix + display(before))} → ${escapeHtml(display(after))}</span></button>`;
  }

  /** Works for planets and moons. A moon has no `energy`. */
  function buildingCard(item, stock, { nodes, energy = null, output, plan = null, queueSize = 0, busy = false, demolishing = false } = {}) {
    const key = ruleKey(item.buildingType);
    const name = buildingName(key);
    const action = buildingActions(item, name, busy, demolishing, output, queueSize, plan);
    const node = nodes?.get(key);
    const { levels, badge, tree } = catalogueInfo(item.levels, node, name, item.currentLevel);
    const missing = node && node.requirements.some((requirement) => !requirement.met);
    if (!item.quote) {
      const price = item.levels?.find(row => numeric(row.level) === numeric(item.currentLevel) + 1)?.cost;
      const storage = price ? storageNeed(price, stock) : '';
      const reason = missing ? requirementList(node.requirements, { onlyMissing: true, storage })
        : item.missingRequirements?.length ? requirementList(item.missingRequirements, { storage })
          : `<p class="order-reason">${icon('info')}${escapeHtml(moonRefusal(item.refusalCode, item) || item.unavailableReason || '')}</p>`;
      return orderCard({ symbol: `b-${key}`, title: name, about: aboutBuilding(key), key, locked: true, stock, level: item.currentLevel, badge, tree, action, body: reason + levels });
    }
    const comparison = plan && !demolishing ? buildingEstimates(item, key, energy, plan) : null;
    const figures = comparison?.figures ?? buildingFigures(key, energy);
    const stats = buildingEffectBadges(figures, comparison?.hint);
    const cost = priceOf(item.quote);
    return orderCard({
      symbol: `b-${key}`, title: name, about: aboutBuilding(key), key, level: item.currentLevel, badge, tree, action, cost, stock, targetLevel: item.nextLevel, seconds: item.quote.timeSeconds, until: demolishing || (!plan && queueSize) ? null : plan?.until ?? 0, mark: energyLines(key, comparison?.outlook ?? energy), forecastTime: comparison?.time, forecasts: stats + improvementBadge(item, key, comparison ? plan : null), body: levels
    });
  }

  // A capped building can still lose a level. Only the upgrade half needs a
  // quote, and stock forecasts must never re-enable it during demolition.
  function buildingActions(item, name, busy, demolishing, output, queueSize, plan = null) {
    const level = numeric(item.currentLevel);
    const seconds = numeric(item.demolitionSeconds);
    const type = escapeHtml(item.buildingType);
    // A linked laboratory can be busy even if this colony has no orders.
    // Keep the quote visible, but never let stock updates clear the refusal.
    let reason = '';
    if (item.upgradeBusy) {
      reason = ruleKey(item.buildingType) === 'research_lab'
        ? t('tooltips.research_busy') : t('refusals.building_in_use', { building: name });
    } else if (demolishing) reason = t('gameplay.buildings.demolition_busy');
    else if (item.queueLimit > 0 && queueSize >= item.queueLimit) reason = t('refusals.building_queue_full', { limit: item.queueLimit });
    const state = item.upgradeBusy ? (ruleKey(item.buildingType) === 'research_lab' ? t('forecast.lab_busy') : t('forecast.in_use'))
      : demolishing ? t('forecast.demolition') : t('forecast.queue_full');
    const unavailable = reason ? ' data-queue-busy' + refusal(reason) + ' data-order-label="' + escapeHtml(state) + '"' : '';
    // Only orders behind a live construction queue are paid later. The
    // display preference for forecasts must never change admission rules.
    const deferred = !reason && item.quote && queueSize && plan && !meta('staff-view');
    // The last completion balance is the next order's starting balance.
    // It already includes earlier payments, production and storage limits.
    const projected = deferred && plan.completion;
    const known = projected && STOCKS.every(key => Number.isFinite(projected[key]));
    const paymentState = !known ? 'check' : STOCKS.some(key =>
      numeric(item.quote[key]) > projected[key]) ? 'risk' : 'covered';
    const payment = deferred ? ` data-pay-later="${paymentState}"` : '';
    const build = item.quote || item.upgradeBusy ? `<button type="button"${item.quote ? ` data-build="${type}"` : ''}${unavailable}${payment} aria-label="${escapeHtml(t('gameplay.build_named', { name, level: numeric(item.nextLevel) }))}">${escapeHtml(t('gameplay.build_level', { level: numeric(item.nextLevel) }))}</button>` : '';
    const adjust = output && level > 0 ? buildingOutput(ruleKey(item.buildingType), name, output) : '';
    const canDemolish = item.demolitionEnabled && level > 0 && seconds > 0;
    if (!adjust && !canDemolish) return build;
    const locked = `<button type="button" disabled>${escapeHtml(t('gameplay.locked'))}</button>`;
    const actions = (build || locked) + adjust;
    if (!canDemolish) return `<div class="building-actions">${actions}</div>`;
    const label = `${t('gameplay.buildings.demolish')} · ${name} · ${level} → ${level - 1} · ${formatDuration(seconds)}`;
    const tip = busy || demolishing || item.demolitionBusy ? refusal(t('refusals.demolition_busy')) : tipText(label);
    return `<div class="building-actions">${actions}<button type="button" class="danger" data-demolish="${type}" data-from="${level}" data-seconds="${seconds}" aria-haspopup="dialog" aria-label="${escapeHtml(label)}"${tip}>${icon('demolish')}</button></div>`;
  }

  function wireDemolition(root, at, place, reload) {
    $$('[data-demolish]', root).forEach((button) => button.addEventListener('click', () => {
      if (button.getAttribute('aria-disabled') === 'true') return;
      return withButtonLock(button, async () => {
        const buildingType = button.dataset.demolish;
        const expectedLevel = numeric(button.dataset.from);
        const name = buildingName(buildingType);
        const sure = await confirmAction({
          title: t('gameplay.buildings.demolish_title', { name, place: place.name, from: expectedLevel, to: expectedLevel - 1 }),
          text: t('gameplay.buildings.demolish_warning', { time: formatDuration(button.dataset.seconds) }),
          confirm: t('gameplay.buildings.demolish'), danger: true
        });
        if (!sure) return;
        try {
          const answer = await sendOnce(`${at}/demolish`, { buildingType, expectedLevel });
          const values = { name, level: numeric(answer.level), time: formatDuration(answer.finishesInSeconds) };
          notify({ tone: 'good', id: 'order', text: t('gameplay.buildings.demolition_started', values) });
        } catch (error) {
          notify({ tone: 'danger', id: 'order', text: error.message });
        }
        // Even a refused order can mean our level or queue is stale.
        shell.refresh();
        if (root.isConnected) await reload();
      });
    }));
  }
