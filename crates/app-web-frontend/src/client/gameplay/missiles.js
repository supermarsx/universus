
  // --- Missiles ---------------------------------------------------------------

  const SILO_SLOTS = { perLevel: 10, anti_ballistic_missile: 1, interplanetary_missile: 2 };

  async function loadMissiles(root) {
    const reload = () => loadMissiles(root);
    loading(root, t('gameplay.loading'));
    try {
      const { planet } = await chosenPlanet(root);
      const yard = `/api/shipyard/${id(planet.id)}`;
      const [buildings, options, queue, flights, tree, reports] = await Promise.all([
        api(`/api/planets/${id(planet.id)}/buildings`), api(`${yard}/build-options?locked=true`), api(`${yard}/queue`), api('/api/missiles'),
        api(`/api/research/tech-tree?planetId=${id(planet.id)}`), api('/api/missiles/reports?limit=5').catch(hiddenFromStaff)
      ]);
      const level = numeric(buildings.find((item) => ruleKey(item.buildingType) === 'missile_silo')?.currentLevel);
      const held = Object.fromEntries(MISSILES.map((key) => [key, 0]));
      presentUnits(planet.missiles).forEach(([key, count]) => { held[key] = count; });
      const used = MISSILES.reduce((total, key) => total + held[key] * SILO_SLOTS[key], 0);
      const slots = level * SILO_SLOTS.perLevel;
      pageHead.fill({ place: planet, facts: [['b-missile_silo', buildingName('missile_silo'), t('gameplay.level', { level })], ['missiles', t('gameplay.overview.stationed'), formatNumber(sum(held))]] });
      const ordered = queue.reduce((total, order) => total + Math.max(0, numeric(order.count) - numeric(order.delivered)) * (SILO_SLOTS[ruleKey(order.shipType)] || 0), 0);
      const space = (key) => Math.max(0, Math.floor((slots - used - ordered) / SILO_SLOTS[key]));
      const stock = stockOf(planet);
      const byKey = new Map(options.map((option) => [ruleKey(option.shipType), option]));
      const nodes = new Map(tree.nodes.map((node) => [ruleKey(node.id), node]));
      const rockets = held.interplanetary_missile;
      const target = parsePlace(query().get('to'));
      const field = (name, label, value, extra = '') => `<div class="field"><label for="launch-${name}">${escapeHtml(label)}</label><input id="launch-${name}" name="${name}" type="number" inputmode="numeric" min="1" step="1" value="${escapeHtml(value ?? '')}" required ${extra}></div>`;
      root.innerHTML = `
        <div class="play-top"><section class="panel"><h2>${escapeHtml(t('gameplay.missiles.silo'))}</h2><p class="big-number">${escapeHtml(t('gameplay.missiles.slots', { used, total: slots }))}</p><progress max="${Math.max(1, slots)}" value="${used}" aria-label="${escapeHtml(t('gameplay.missiles.silo'))}"></progress><p class="field-hint">${escapeHtml(level ? t('gameplay.missiles.slot_text', { level }) : t('gameplay.missiles.no_silo'))}</p>${unitTiles(held, t('gameplay.missiles.empty'))}</section>
        ${queuePanel({ title: t('gameplay.shipyard.queue'), empty: t('gameplay.missiles.queue_empty'), items: queue.filter((order) => MISSILES.includes(ruleKey(order.shipType))).map(unitQueueItem) })}</div>
        <section class="order-section"><h2>${escapeHtml(t('gameplay.missiles.build'))}</h2><ul class="order-grid">${MISSILES.map((key) => (byKey.get(key)?.available ? unitCard(byKey.get(key), stock, held[key], space(key)) : lockedCard(`u-${key}`, nodes.get(key), unitName(key), aboutUnit(key), byKey.get(key), stock))).join('')}</ul></section>
        <div class="columns"><section class="panel"><h2>${escapeHtml(t('gameplay.missiles.launch'))}</h2>${rockets ? `<form method="post" id="launch-form" novalidate><div class="target-row">${field('system', t('gameplay.galaxy.system'), target?.system ?? planet.system)}${field('position', t('gameplay.galaxy.position'), target?.position)}${field('missiles', t('gameplay.missiles.count'), 1, `max="${rockets}"`)}</div><div class="field"><label for="launch-primary">${escapeHtml(t('gameplay.missiles.primary'))}</label><select id="launch-primary" name="primary"><option value="">${escapeHtml(t('gameplay.missiles.any'))}</option>${DEFENCES.map((key) => `<option value="${key}">${escapeHtml(unitName(key))}</option>`).join('')}</select></div><div id="launch-plan" class="launch-plan" aria-live="polite"></div><button type="submit">${icon('missiles')}<span>${escapeHtml(t('gameplay.missiles.fire'))}</span></button><p class="form-feedback" role="status"></p></form>` : emptyState(t('gameplay.missiles.none_ready'))}</section>
        <section class="panel"><h2>${escapeHtml(t('gameplay.missiles.in_flight'))}</h2>${flights.length ? queueList(flights.map((flight) => ({ title: t('gameplay.count_of', { amount: numeric(flight.missiles), name: unitName('interplanetary_missile') }), detail: `${place(flight.origin)} → ${place(flight.target)}`, remaining: Math.max(0, numeric(flight.arrivesAt) - serverNow() / 1000), total: numeric(flight.arrivesAt) - numeric(flight.launchedAt) }))) : emptyState(t('gameplay.missiles.none_in_flight'))}<h3>${escapeHtml(t('gameplay.missiles.last'))}</h3>${reports.length ? `<ul class="report-list">${reports.map(missileRow).join('')}</ul>` : emptyState(t('gameplay.missiles.no_reports'))}</section></div>`;
      wireUnitForms(root, options, (shipType, quantity) => sendOnce('/api/shipyard/build', { planetId: planet.id, shipType, quantity }), reload);
      wireCancel(root, (order) => `${yard}/queue/${id(order)}/cancel`, reload);
      wireLaunch(root, planet, reload);
      drawForecasts(root);
      startCountdowns(root, soon(reloadView));
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

  function wireLaunch(root, planet, reload) {
    const form = $('#launch-form', root);
    if (!form) return;
    const plan = $('#launch-plan', form);
    const fields = form.elements;
    let timer = 0;
    let round = 0;
    const order = () => ({
      originPlanetId: String(planet.id), targetGalaxy: planet.galaxy, targetSystem: Math.floor(numeric(fields.system.value)), targetPosition: Math.floor(numeric(fields.position.value)),
      missiles: Math.floor(numeric(fields.missiles.value)), ...(fields.primary.value ? { primaryTarget: fields.primary.value } : {})
    });
    async function draw() {
      const mine = ++round;
      const wanted = order();
      if (!wanted.targetSystem || !wanted.targetPosition || wanted.missiles < 1) {
        plan.innerHTML = `<p class="plan-hint">${icon('info')}<span>${escapeHtml(t('gameplay.fleet.pick_target'))}</span></p>`;
        return;
      }
      const answer = await captureApi('/api/missiles/preview', { method: 'POST', body: jsonBody(wanted) });
      if (mine !== round || !plan.isConnected) return;
      plan.innerHTML = answer.ok
        ? `<p class="plan-hint">${icon('clock')}<span>${escapeHtml(t('gameplay.missiles.plan', { time: formatDuration(answer.value.durationSeconds), distance: numeric(answer.value.distanceSystems), range: numeric(answer.value.rangeSystems) }))}</span></p>`
        : `<p class="plan-hint is-error">${icon('warning')}<span>${escapeHtml(answer.error)}</span></p>`;
    }
    form.addEventListener('input', () => { feedback(form, ''); window.clearTimeout(timer); timer = window.setTimeout(draw, 250); });
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const wanted = order();
      if (!wanted.targetSystem || !wanted.targetPosition || wanted.missiles < 1) return feedback(form, t('gameplay.fleet.pick_target'), true);
      withButtonLock($('[type="submit"]', form), async () => {
        try {
          const answer = await send('/api/missiles/launch', { ...wanted, commandId: commands.idFor(wanted) });
          commands.settled();
          notify({ tone: 'good', id: 'missiles', text: t('gameplay.missiles.fired', { count: wanted.missiles, place: place(answer.attack.target), time: shortMoment(answer.attack.arrivesAt) }) });
          reload();
        } catch (error) {
          commands.settled(error);
          feedback(form, error.message, true);
        }
      });
    });
    draw();
  }
