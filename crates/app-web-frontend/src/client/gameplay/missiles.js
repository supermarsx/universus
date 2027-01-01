
  // --- Missiles ---------------------------------------------------------------

  const SILO_SLOTS = { perLevel: 10, anti_ballistic_missile: 1, interplanetary_missile: 2 };

  function missileProfile(root, option, { planets, queue, flights, held, level, free, requirements, prediction }) {
    if (!option) return;
    const key = ruleKey(option.shipType);
    const card = $(`[data-card="${key}"]`, root);
    if (!card) return;
    const strike = key === 'interplanetary_missile';
    const label = name => escapeHtml(t(`gameplay.missiles.${name}`));
    const queued = queue.filter(order => ruleKey(order.shipType) === key)
      .reduce((n, order) => n + Math.max(0, numeric(order.count) - numeric(order.delivered)), 0);
    const rows = [
      [escapeHtml(t('gameplay.overview.stationed')), formatNumber(held[key])],
      [label('queued'), formatNumber(queued)],
      [label('room'), formatNumber(Math.floor(free / SILO_SLOTS[key]))],
      [label('role'), label(strike ? 'strike' : 'automatic')],
      [label('silo'), escapeHtml(t('gameplay.level', { level }))],
      [label('per_slot'), formatNumber(SILO_SLOTS[key])],
      [label('free'), formatNumber(free)],
      [escapeHtml(t('gameplay.duration')), option.buildTimeSeconds == null ? '—' : escapeHtml(formatDuration(option.buildTimeSeconds))]
    ];
    if (strike && option.stats) rows.push([escapeHtml(t('gameplay.spec.attack')), statNumber(option.stats.attack)]);
    if (!strike) rows.push([label('intercepted'), '1 : 1']);
    const summary = rows.slice(0, 3).map(([name, value]) => `<div><dt>${name}</dt><dd>${value}</dd></div>`).join('');
    $('.order-about', card)?.insertAdjacentHTML('afterend', `<dl class="unit-summary">${summary}</dl>`);
    const stock = planets.map(planet => [planet, new Map(presentUnits(planet.missiles)).get(key) || 0]).filter(([, count]) => count);
    const stores = stock.map(([planet, count]) => `<li><span><bdi>${escapeHtml(planet.name)}</bdi><small>${coordinates(planet)}</small></span><b>${formatNumber(count)}</b></li>`).join('');
    const moving = strike && flights.length ? `<h3>${label('in_flight')}</h3><ul>${flights.map(flight => `<li><span>${escapeHtml(place(flight.origin))} → ${escapeHtml(place(flight.target))}<small>${label('flight')} · ${escapeHtml(formatDuration(numeric(flight.arrivesAt) - numeric(flight.launchedAt)))}</small></span><b>${formatNumber(flight.missiles)}</b></li>`).join('')}</ul>` : '';
    const profile = () => `<div class="unit-data"><section><h3>${escapeHtml(t('gameplay.spec.specs'))}</h3>
      <table><tbody>${rows.map(([name, value]) => `<tr><th scope="row">${name}</th><td>${value}</td></tr>`).join('')}</tbody></table>
      ${strike ? `<p class="field-hint">${prediction.current || label('range_note')}</p>` : ''}
      <p class="field-hint">${label('no_rapid')}</p></section>
      <section><h3>${escapeHtml(t('gameplay.spec.locations'))}</h3>
      ${stores ? `<ul>${stores}</ul><strong>${escapeHtml(t('gameplay.spec.owned'))}<b>${formatNumber(stock.reduce((n, [, count]) => n + count, 0))}</b></strong>` : escapeHtml(t('gameplay.spec.none'))}
      ${moving}<h3>${escapeHtml(t('gameplay.research.tree'))}</h3>${requirementList(requirements)}</section></div>`;
    for (const button of $$(`[data-thing="u-${key}"]`, root)) unitDetails.set(button.closest('.order-card, li'), { get profile() { return profile(); } });
  }

  async function loadMissiles(root) {
    const reload = () => loadMissiles(root);
    const current = beginOrders(root);
    try {
      const { planet, planets } = await chosenPlanet(root);
      const yard = `/api/shipyard/${id(planet.id)}`;
      const [buildings, options, queue, flights, tree, reports, builds, timing] = await Promise.all([
        api(`/api/planets/${id(planet.id)}/buildings`), api(`${yard}/build-options?locked=true`), api(`${yard}/queue`), api('/api/missiles'),
        api(`/api/research/tech-tree?planetId=${id(planet.id)}`), api('/api/missiles/reports?limit=5').catch(hiddenFromStaff),
        api(`/api/planets/${id(planet.id)}/build-queue`), captureApi('/api/themes/current')
      ]);
      if (!current()) return;
      setOrderTiming(timing);
      const level = numeric(buildings.find((item) => ruleKey(item.buildingType) === 'missile_silo')?.currentLevel);
      const held = Object.fromEntries(MISSILES.map((key) => [key, 0]));
      presentUnits(planet.missiles).forEach(([key, count]) => { held[key] = count; });
      const used = MISSILES.reduce((total, key) => total + held[key] * SILO_SLOTS[key], 0);
      const slots = level * SILO_SLOTS.perLevel;
      pageHead.fill({ place: planet, facts: [['b-missile_silo', buildingName('missile_silo'), t('gameplay.level', { level })], ['missiles', t('gameplay.overview.stationed'), formatNumber(sum(held))]] });
      const ordered = queue.reduce((total, order) => total + Math.max(0, numeric(order.count) - numeric(order.delivered)) * (SILO_SLOTS[ruleKey(order.shipType)] || 0), 0);
      const silo = { capacity: slots, free: Math.max(0, slots - used - ordered) };
      const stock = stockOf(planet);
      const byKey = new Map(options.map((option) => [ruleKey(option.shipType), option]));
      const nodes = new Map(tree.nodes.map((node) => [ruleKey(node.id), node]));
      const rockets = held.interplanetary_missile;
      const target = parsePlace(query().get('to'));
      const field = (name, label, value, extra = '') => `<div class="field"><label for="launch-${name}">${escapeHtml(label)}</label><input id="launch-${name}" name="${name}" type="number" inputmode="numeric" min="1" step="1" value="${escapeHtml(value ?? '')}" required ${extra}></div>`;
      orderBoard(root, planet.id, `
        <div class="play-top"><section class="panel"><h2>${escapeHtml(t('gameplay.missiles.silo'))}</h2><p class="big-number">${escapeHtml(t('gameplay.missiles.slots', { used, total: slots }))}</p><progress max="${Math.max(1, slots)}" value="${used}" aria-label="${escapeHtml(t('gameplay.missiles.silo'))}"></progress><p class="field-hint">${escapeHtml(level ? t('gameplay.missiles.slot_text', { level }) : t('gameplay.missiles.no_silo'))}</p>${unitTiles(held, t('gameplay.missiles.empty'))}</section>
        ${queuePanel({ title: t('gameplay.shipyard.queue'), empty: t('gameplay.missiles.queue_empty'), unitOrders: queue, items: queue.filter((order) => MISSILES.includes(ruleKey(order.shipType))).map(unitQueueItem) })}</div>
        <section class="order-section"><h2>${escapeHtml(t('gameplay.missiles.build'))}</h2><ul class="order-grid">${MISSILES.map((key) => (byKey.get(key)?.available ? unitCard(byKey.get(key), stock, held[key], { queue, builds, silo: { ...silo, perUnit: SILO_SLOTS[key] } }) : lockedCard(`u-${key}`, nodes.get(key), unitName(key), aboutUnit(key), byKey.get(key), stock))).join('')}</ul></section>
        <div class="columns"><section class="panel"><h2>${escapeHtml(t('gameplay.missiles.launch'))}</h2>${rockets ? `<form method="post" id="launch-form" novalidate><div class="target-row">${field('system', t('gameplay.galaxy.system'), target?.system ?? planet.system)}${field('position', t('gameplay.galaxy.position'), target?.position)}${field('missiles', t('gameplay.missiles.count'), 1, `max="${rockets}"`)}</div><div class="field"><label for="launch-primary">${escapeHtml(t('gameplay.missiles.primary'))}</label><select id="launch-primary" name="primary"><option value="">${escapeHtml(t('gameplay.missiles.any'))}</option>${DEFENCES.map((key) => `<option value="${key}">${escapeHtml(unitName(key))}</option>`).join('')}</select></div><div id="launch-plan" class="launch-plan" aria-live="polite"></div><button type="submit">${icon('missiles')}<span>${escapeHtml(t('gameplay.missiles.fire'))}</span></button><p class="form-feedback" role="status"></p></form>` : emptyState(t('gameplay.missiles.none_ready'))}</section>
        <section class="panel"><h2>${escapeHtml(t('gameplay.missiles.in_flight'))}</h2>${flights.length ? queueList(flights.map((flight) => ({ order: { shipType: 'interplanetary_missile' }, title: t('gameplay.count_of', { amount: numeric(flight.missiles), name: unitName('interplanetary_missile') }), detail: `${place(flight.origin)} → ${place(flight.target)}`, remaining: Math.max(0, numeric(flight.arrivesAt) - serverNow() / 1000), total: numeric(flight.arrivesAt) - numeric(flight.launchedAt) }))) : emptyState(t('gameplay.missiles.none_in_flight'))}<h3>${escapeHtml(t('gameplay.missiles.last'))}</h3>${reports.length ? `<ul class="report-list">${reports.map(missileRow).join('')}</ul>` : emptyState(t('gameplay.missiles.no_reports'))}</section></div>`);
      // Reuse the server's target-specific calculation, including both fleet speed factors.
      const prediction = { current: '' };
      for (const key of MISSILES) missileProfile(root, byKey.get(key), {
        planets, queue, flights, held, level, prediction, free: Math.max(0, slots - used - ordered), requirements: nodes.get(key)?.requirements ?? []
      });
      wireUnitForms(root, options, (shipType, quantity) => sendOnce('/api/shipyard/build', { planetId: planet.id, shipType, quantity }), reload);
      wireCancel(root, (order) => `${yard}/queue/${id(order)}/cancel`, reload);
      wireLaunch(root, planet, reload, prediction);
      drawForecasts(root);
      startCountdowns(root, soon(reloadView));
      finishOrders(root);
    } catch (error) { if (current()) failure(root, error, reload); }
  }

  function wireLaunch(root, planet, reload, prediction) {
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
      if (answer.ok) {
        const { durationSeconds, distanceSystems, rangeSystems } = answer.value;
        const target = place({ galaxy: wanted.targetGalaxy, system: wanted.targetSystem, position: wanted.targetPosition });
        prediction.current = `<bdi>${escapeHtml(target)}</bdi> · ${escapeHtml(t('gameplay.missiles.plan', { time: formatDuration(durationSeconds), distance: numeric(distanceSystems), range: numeric(rangeSystems) }))}`;
      }
      plan.innerHTML = answer.ok
        ? `<p class="plan-hint">${icon('clock')}<span>${prediction.current}</span></p>`
        : `<p class="plan-hint is-error">${icon('warning')}<span>${escapeHtml(answer.error)}</span></p>`;
    }
    form.addEventListener('input', () => {
      ++round;
      prediction.current = '';
      plan.textContent = '';
      feedback(form, '');
      window.clearTimeout(timer);
      timer = window.setTimeout(draw, 250);
    });
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const wanted = order();
      if (!wanted.targetSystem || !wanted.targetPosition || wanted.missiles < 1) return feedback(form, t('gameplay.fleet.pick_target'), true);
      withButtonLock($('[type="submit"]', form), async () => {
        try {
          const answer = await send('/api/missiles/launch', { ...wanted, commandId: commands.idFor(wanted) });
          commands.settled();
          form.reset();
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
