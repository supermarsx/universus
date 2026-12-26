
  // --- Buildings ------------------------------------------------------------

  const BUILDING_GROUPS = [
    [() => t('gameplay.buildings.resources'), ['metal_mine', 'crystal_mine', 'deuterium_synthesizer', 'solar_plant', 'fusion_reactor', 'metal_storage', 'crystal_storage', 'deuterium_tank']],
    [() => t('gameplay.buildings.facilities'), null]
  ];

  async function loadBuildings(root) {
    const reload = () => loadBuildings(root);
    loading(root, t('gameplay.loading'));
    try {
      const { planet } = await chosenPlanet(root);
      const at = `/api/planets/${id(planet.id)}`;
      const readOnly = meta('staff-view');
      const [catalog, queue, tree, about, settings, vacation] = await Promise.all([
        api(`${at}/buildings`), api(`${at}/build-queue`), api(`/api/research/tech-tree?planetId=${id(planet.id)}`), captureApi(`${at}/energy`),
        !readOnly && captureApi(`${at}/production-settings`), !readOnly && captureApi('/api/account/vacation')
      ]);
      const output = settings.ok ? { values: settings.value, paused: !vacation.ok || vacation.value.active } : null;
      // The page is of use without it, too.
      const energy = about.ok ? about.value : null;
      const running = queue.find(isRunning);
      const demolishing = queue.some((order) => order.isDemolition);
      pageHead.fill({
        place: planet,
        running: running && { symbol: 'buildings', text: buildingOrderTitle(running), endsIn: running.finishesInSeconds },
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
      root.innerHTML = `
        ${energy ? energyStrip(shortageIn(energy), energyWays(energy.ways, stock)) : ''}
        <div class="play-top${output ? ' building-summary' : ''}">${queuePanel({
          title: t('gameplay.buildings.queue'), empty: t('gameplay.buildings.queue_empty'),
          items: queue.map(buildingQueueItem)
        })}
        ${output ? buildingProduction(output) : ''}
        <section class="panel fields-panel"><h2>${escapeHtml(t('gameplay.overview.fields'))}</h2><p class="big-number">${escapeHtml(t('gameplay.of', { amount: numeric(planet.fieldsUsed), total: numeric(planet.fieldsMax) }))}</p><progress max="${numeric(planet.fieldsMax)}" value="${numeric(planet.fieldsUsed)}" aria-label="${escapeHtml(t('gameplay.overview.fields'))}"></progress><p class="field-hint">${escapeHtml(full ? t('gameplay.buildings.fields_full') : t('gameplay.buildings.fields_text'))}</p></section></div>
        ${BUILDING_GROUPS.map(([title, keys]) => `<section class="order-section"><h2>${escapeHtml(title())}</h2><ul class="order-grid">${catalog.filter((item) => (keys ? keys.includes(ruleKey(item.buildingType)) : !listed.includes(ruleKey(item.buildingType)))).map((item) => buildingCard(item, stock, { nodes, energy, output, busy: queue.length > 0, demolishing })).join('')}</ul></section>`).join('')}`;
      wireCatalogueTrees(root, nodes);
      $$('[data-output]', root).forEach(button => button.addEventListener('click', () =>
        withButtonLock(button, () => openProduction(planet, button, button.dataset.output))));
      wireOrder(root, '[data-build]', async (button) => {
        const answer = await sendOnce(`${at}/build`, { buildingType: button.dataset.build }, button.getAttribute('aria-label'));
        const values = { name: buildingName(answer.buildingType), level: numeric(answer.levelTarget), time: formatDuration(answer.finishesInSeconds) };
        return answer.status === 'waiting' ? t('gameplay.buildings.waits', values) : t('gameplay.buildings.started', values);
      }, reload);
      wireDemolition(root, at, planet, reload);
      wireCancel(root, (order) => `${at}/build-queue/${id(order)}/cancel`, reload);
      drawForecasts(root);
      startCountdowns(root, soon(reloadView));
      finish(root);
      showWanted(root);
      showEnergy(root);
    } catch (error) { failure(root, error, reload); }
  }

  function buildingQueueItem(order) {
    const title = buildingOrderTitle(order);
    return {
      title,
      detail: order.isDemolition ? t('gameplay.buildings.keep_level')
        : isRunning(order) ? t('gameplay.buildings.building') : t('gameplay.buildings.pays_later'),
      remaining: isRunning(order) ? order.finishesInSeconds : null, total: order.finishesInSeconds,
      action: cancelButton(order.queueId ?? order.orderId, title, order.isDemolition)
    };
  }

  function buildingProduction(output) {
    const percent = new Intl.NumberFormat(language, { style: 'percent' });
    const mines = ['metal', 'crystal', 'deuterium'].map((resource, index) => {
      const field = OUTPUT_KEYS[index];
      return `<div><dt>${icon(resource)}${escapeHtml(RESOURCE_LABELS[resource]())}</dt><dd>${escapeHtml(percent.format((output.values[field] ?? 100) / 100))}</dd></div>`;
    });
    return `<section class="panel production-summary"><h2>${escapeHtml(t('gameplay.production.title'))}</h2><dl>${mines.join('')}</dl>
      <button type="button" class="secondary compact-button" data-output="" aria-haspopup="dialog"${output.paused ? ' disabled' : ''}>${icon('adjust-output')}${escapeHtml(t('gameplay.production.adjust'))}</button></section>`;
  }

  function buildingOutput(key, name, output) {
    const field = OUTPUT_KEYS.find(value => ruleKey(value) === key);
    if (!field) return '';
    const percent = new Intl.NumberFormat(language, { style: 'percent' }).format((output.values[field] ?? 100) / 100);
    const label = t('gameplay.production.adjust') + ' · ' + percent;
    return `<button class="secondary" type="button" data-output="${field}" aria-haspopup="dialog" aria-label="${escapeHtml(label + ' · ' + name)}"${tipText(label)}${output.paused ? ' disabled' : ''}>${icon('adjust-output')}</button>`;
  }

  function catalogueInfo(rows, node, name, level) {
    const levels = rows?.length ? `<template data-levels="${escapeHtml(JSON.stringify(rows))}"></template>` : '';
    const tree = node ? `<button type="button" class="tool building-tree" data-building-tree aria-haspopup="dialog" aria-label="${escapeHtml(t('gameplay.research.tree') + ' · ' + name)}"${tipText(t('gameplay.research.tree'))}>${icon('tech-tree')}</button>` : '';
    const badge = tree + levelChip(level);
    return { levels, badge };
  }

  function wireCatalogueTrees(root, nodes) {
    $$('[data-building-tree]', root).forEach(button => buildingTrees.set(button, nodes));
  }

  function forecastBadge(resource, label, before, after, deficit = false) {
    const values = `${before} → ${after}`;
    return `<button type="button" class="forecast-badge${deficit ? ' is-deficit' : ''}"${tipText(`${label} · ${values}`)}>${icon(resource)}<span class="sr-only">${escapeHtml(label)}</span><span>${escapeHtml(values)}</span></button>`;
  }

  /** Works for planets and moons. A moon has no `energy`. */
  function buildingCard(item, stock, { nodes, energy = null, output, busy = false, demolishing = false } = {}) {
    const key = ruleKey(item.buildingType);
    const name = buildingName(key);
    const action = buildingActions(item, name, busy, demolishing, output);
    const node = nodes?.get(key);
    const { levels, badge } = catalogueInfo(item.levels, node, name, item.currentLevel);
    const missing = node && node.requirements.some((requirement) => !requirement.met);
    if (!item.quote) {
      const reason = missing ? requirementList(node.requirements, { onlyMissing: true })
        : item.missingRequirements?.length ? requirementList(item.missingRequirements)
          : `<p class="order-reason">${icon('info')}${escapeHtml(moonRefusal(item.refusalCode, item) || item.unavailableReason || '')}</p>`;
      return orderCard({ symbol: `b-${key}`, title: name, about: aboutBuilding(key), key, locked: true, stock, level: item.currentLevel, badge, body: reason + levels, action });
    }
    const next = energy?.nextLevels.find(row => row.building === key);
    const mine = energy?.mines.find(row => row.building === key);
    const stats = [];
    if (mine && next?.gain != null) {
      const now = Math.round(numeric(mine.perHour));
      const after = Math.round(numeric(mine.perHour) + numeric(next.gain));
      const resource = MINE_OF[key];
      stats.push(forecastBadge(resource, t('forecast.mine.now', { name: RESOURCE_LABELS[resource]() }), formatNumber(now), formatNumber(after)));
    }
    if (next && numeric(next.net) !== numeric(energy.net)) {
      stats.push(forecastBadge('energy', RESOURCE_LABELS.energy(), signed(energy.net), signed(next.net), numeric(next.net) < 0));
    }
    const cost = priceOf(item.quote);
    return orderCard({
      symbol: `b-${key}`, title: name, about: aboutBuilding(key), key, level: item.currentLevel, badge, cost, stock, seconds: item.quote.timeSeconds, mark: energyLines(key, energy), forecasts: stats.join(''), body: levels, action
    });
  }

  // A capped building can still lose a level. Only the upgrade half needs a
  // quote, and stock forecasts must never re-enable it during demolition.
  function buildingActions(item, name, busy, demolishing, output) {
    const level = numeric(item.currentLevel);
    const seconds = numeric(item.demolitionSeconds);
    const type = escapeHtml(item.buildingType);
    const unavailable = demolishing ? ' data-queue-busy' + refusal(t('gameplay.buildings.demolition_busy')) : '';
    const build = item.quote ? `<button type="button" data-build="${type}"${unavailable} aria-label="${escapeHtml(t('gameplay.build_named', { name, level: numeric(item.nextLevel) }))}">${escapeHtml(t('gameplay.build_level', { level: numeric(item.nextLevel) }))}</button>` : '';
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
