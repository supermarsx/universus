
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
      const [catalog, queue, tree, about] = await Promise.all([
        api(`${at}/buildings`), api(`${at}/build-queue`), api(`/api/research/tech-tree?planetId=${id(planet.id)}`), captureApi(`${at}/energy`)
      ]);
      // The page is of use without it, too.
      const energy = about.ok ? about.value : null;
      const running = queue.find(isRunning);
      pageHead.fill({
        place: planet,
        running: running && { symbol: 'buildings', text: t('gameplay.to_level', { name: buildingName(running.buildingType), level: numeric(running.levelTarget) }), endsIn: running.finishesInSeconds },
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
        <div class="play-top">${queuePanel({
          title: t('gameplay.buildings.queue'), empty: t('gameplay.buildings.queue_empty'),
          items: queue.map((order) => ({
            title: t('gameplay.to_level', { name: buildingName(order.buildingType), level: numeric(order.levelTarget) }),
            detail: isRunning(order) ? t('gameplay.buildings.building') : t('gameplay.buildings.pays_later'),
            remaining: isRunning(order) ? order.finishesInSeconds : null, total: order.finishesInSeconds,
            action: cancelButton(order.queueId, buildingName(order.buildingType))
          }))
        })}
        <section class="panel fields-panel"><h2>${escapeHtml(t('gameplay.overview.fields'))}</h2><p class="big-number">${escapeHtml(t('gameplay.of', { amount: numeric(planet.fieldsUsed), total: numeric(planet.fieldsMax) }))}</p><progress max="${numeric(planet.fieldsMax)}" value="${numeric(planet.fieldsUsed)}" aria-label="${escapeHtml(t('gameplay.overview.fields'))}"></progress><p class="field-hint">${escapeHtml(full ? t('gameplay.buildings.fields_full') : t('gameplay.buildings.fields_text'))}</p></section></div>
        ${BUILDING_GROUPS.map(([title, keys]) => `<section class="order-section"><h2>${escapeHtml(title())}</h2><ul class="order-grid">${catalog.filter((item) => (keys ? keys.includes(ruleKey(item.buildingType)) : !listed.includes(ruleKey(item.buildingType)))).map((item) => buildingCard(item, stock, { nodes, energy, busy: queue.length > 0 })).join('')}</ul></section>`).join('')}`;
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

  /** Works for planets and moons. A moon has no `energy`. */
  function buildingCard(item, stock, { nodes, energy = null, busy = false } = {}) {
    const key = ruleKey(item.buildingType);
    const name = buildingName(key);
    const demolition = demolitionButton(item, name, busy);
    const node = nodes?.get(key);
    const missing = node && node.requirements.some((requirement) => !requirement.met);
    if (!item.quote) {
      const reason = missing ? requirementList(node.requirements, { onlyMissing: true })
        : item.missingRequirements?.length ? requirementList(item.missingRequirements)
          : `<p class="order-reason">${icon('info')}${escapeHtml(moonRefusal(item.refusalCode, item) || item.unavailableReason || '')}</p>`;
      return orderCard({ symbol: `b-${key}`, title: name, about: aboutBuilding(key), key, locked: true, stock, level: item.currentLevel, badge: levelChip(item.currentLevel), body: reason, action: demolition });
    }
    const cost = priceOf(item.quote);
    return orderCard({
      symbol: `b-${key}`, title: name, about: aboutBuilding(key), key, level: item.currentLevel, badge: levelChip(item.currentLevel), cost, stock, seconds: item.quote.timeSeconds, mark: energyLines(key, energy),
      action: `<button type="button" data-build="${escapeHtml(item.buildingType)}" aria-label="${escapeHtml(t('gameplay.build_named', { name, level: numeric(item.nextLevel) }))}">${escapeHtml(t('gameplay.build_level', { level: numeric(item.nextLevel) }))}</button>${demolition}`
    });
  }

  // Taking down a level never needs an upgrade quote or an empty field.
  function demolitionButton(item, name, busy) {
    const level = numeric(item.currentLevel);
    if (!item.demolitionEnabled || level < 1) return '';
    const action = t('gameplay.buildings.demolish');
    const blocked = busy || item.demolitionBusy ? refusal(t('refusals.demolition_busy')) : '';
    return `<button type="button" class="secondary" data-demolish="${escapeHtml(item.buildingType)}" data-from="${level}" aria-haspopup="dialog" aria-label="${escapeHtml(action)} · ${escapeHtml(name)} · ${level} → ${level - 1}"${blocked}>${escapeHtml(action)}</button>`;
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
          text: t('gameplay.buildings.demolish_warning'), confirm: t('gameplay.buildings.demolish'), danger: true
        });
        if (!sure) return;
        try {
          const answer = await sendOnce(`${at}/demolish`, { buildingType, expectedLevel });
          notify({ tone: 'good', id: 'order', text: t('gameplay.buildings.demolished', { name, level: numeric(answer.level) }) });
        } catch (error) {
          notify({ tone: 'danger', id: 'order', text: error.message });
        }
        // Even a refused order can mean our level or queue is stale.
        shell.refresh();
        if (root.isConnected) await reload();
      });
    }));
  }
