
  // --- Moons: buildings, units, phalanx and jump gate -------------------------

  async function loadMoons(root) {
    const reload = () => loadMoons(root);
    const current = beginOrders(root);
    try {
      const moons = await api('/api/moons');
      if (!current()) return;
      if (!moons.length) {
        catalogueLight(root, null);
        root.innerHTML = `<section class="panel empty-page"><span class="empty-moon" aria-hidden="true"></span><h2>${escapeHtml(t('gameplay.moons.none'))}</h2><p>${escapeHtml(t('gameplay.moons.none_text'))}</p><a class="button secondary" href="/galaxy">${escapeHtml(t('gameplay.moons.to_galaxy'))}</a></section>`;
        return finish(root);
      }
      const wanted = query();
      const moon = moons.find((item) => String(item.id) === (root.dataset.moon || wanted.get('moon'))) || moons.find((item) => String(item.planetId) === String(root.dataset.selectedPlanet)) || moons[0];
      root.dataset.moon = moon.id;
      const at = `/api/moons/${id(moon.id)}`;
      const [buildings, builds, units, unitQueue, scans, planets, fleets, attacks, timing] = await Promise.all([
        api(`${at}/buildings`), api(`${at}/build-queue`), api(`${at}/units`), api(`${at}/unit-queue`), api(`${at}/phalanx/scans`).catch(hiddenFromStaff),
        api('/api/planets'), api('/api/fleet'), incomingAttacks(), captureApi('/api/themes/current')
      ]);
      const plan = buildingPlan(builds, timing);
      if (!current()) return;
      setOrderTiming(timing);
      const demolishing = builds.some((order) => order.isDemolition);
      const parent = planets.find((item) => String(item.id) === String(moon.planetId));
      const phalanx = numeric(moon.buildings.sensorPhalanx);
      const tabs = [['buildings', t('page.buildings')], ['units', t('gameplay.moons.units')], ['phalanx', t('gameplay.moons.phalanx')], ['gate', t('gameplay.moons.gate')]];
      const chosen = root.dataset.tab || (tabs.some(([name]) => name === wanted.get('tab')) ? wanted.get('tab') : 'buildings');
      const stock = stockOf({ ...moon, isMoon: true });
      const target = parsePlace(wanted.get('to'));
      const panel = (name, contents) => `<div id="panel-${name}" role="tabpanel" aria-labelledby="tab-${name}"${name === chosen ? '' : ' hidden'}>${contents}</div>`;
      const held = new Map([...presentUnits(moon.ships), ...presentUnits(moon.defences)]);
      catalogueLight(root, moon);
      orderBoard(root, moon.id, `
        ${moons.length > 1 ? `<ul class="moon-choice">${moons.map((item) => `<li><button type="button" class="colony-choice" data-moon="${escapeHtml(item.id)}"${item === moon ? ' aria-current="true"' : ''}>${globe(item)}<span class="colony-text"><strong dir="auto">${escapeHtml(item.name)}</strong><small>${place(item)}</small></span></button></li>`).join('')}</ul>` : ''}
        <section class="planet-hero">${homeworld.html()}</section>
        <section class="panel moon-head"><div><h2 dir="auto">${escapeHtml(moon.name)}</h2><p>${galaxyLink(moon)} · ${worldName(moon) ? `${tipWord(escapeHtml(worldName(moon)), tipCard(worldCard(moon)))} · ` : ''}${escapeHtml(t('gameplay.kilometres', { amount: numeric(moon.diameter) }))} · ${escapeHtml(t('gameplay.moons.fields', { used: numeric(moon.fieldsUsed), total: numeric(moon.fieldsMax) }))}</p>${costList(moon) === '<ul class="cost"></ul>' ? `<p class="field-hint">${escapeHtml(t('gameplay.moons.no_stock'))}</p>` : costList(moon)}</div><a class="button secondary" href="/fleet?from=moon-${id(moon.id)}">${icon('fleet')}<span>${escapeHtml(t('gameplay.overview.send_fleet'))}</span></a></section>
        <div class="tabs" role="tablist" aria-label="${escapeHtml(t('page.moons'))}">${tabs.map(([name, label]) => `<button type="button" class="tab" role="tab" id="tab-${name}" aria-controls="panel-${name}" aria-selected="${name === chosen}" data-tab="${name}">${escapeHtml(label)}</button>`).join('')}</div>
        ${panel('buildings', `${queuePanel({ title: t('gameplay.buildings.queue'), empty: t('gameplay.moons.queue_empty'), limit: buildings[0]?.queueLimit, bonus: buildings[0]?.queueBonus, items: builds.map(buildingQueueItem) })}${forecastMode(plan, root)}<ul class="order-grid order-section">${buildings.map((item) => buildingCard(item, stock, { plan, queueSize: builds.length, busy: builds.length > 0 || unitQueue.length > 0, demolishing })).join('')}</ul>`)}
        ${panel('units', `<section class="panel"><h2>${escapeHtml(t('gameplay.overview.stationed'))}</h2>${unitTiles({ ...moon.ships, ...moon.defences }, t('gameplay.overview.none_stationed'))}</section>${queuePanel({ title: t('gameplay.shipyard.queue'), empty: t('gameplay.shipyard.queue_empty'), unitOrders: unitQueue, items: unitQueue.map(unitQueueItem) })}<section class="order-section">${units.length ? `<ul class="order-grid">${units.map((option) => unitCard(option, stock, held.get(ruleKey(option.shipType)) || 0, { queue: unitQueue, builds })).join('')}</ul>` : emptyState(t('gameplay.moons.no_units'))}</section>`)}
        ${panel('phalanx', phalanx ? phalanxPanel(moon, phalanx, scans, target) : lockedPart('phalanx', t('gameplay.moons.no_phalanx'), t('gameplay.moons.phalanx_text')))}
        ${panel('gate', moon.hasJumpGate ? gatePanel(moon, moons) : lockedPart('gate', t('gameplay.moons.no_gate'), t('gameplay.moons.gate_text')))}`);
      homeworld.start(root, { at: moon, kind: 'moon', parent, fleets, attacks, builds, units: unitQueue });
      $$('.moon-choice [data-moon]', root).forEach((button) => button.addEventListener('click', () => { root.dataset.moon = button.dataset.moon; reload(); }));
      keepTab(root);
      wireOrder(root, '[data-build]', async (button) => {
        const answer = await sendOnce(`${at}/build`, { buildingType: button.dataset.build }, button.getAttribute('aria-label')).catch((error) => {
          error.message = moonRefusal(error.code, error.answer) || error.message;
          throw error;
        });
        return t('gameplay.moons.ordered', { name: buildingName(answer.itemType ?? button.dataset.build) });
      }, reload);
      wireForecastNotice(root);
      wireDemolition(root, at, moon, reload);
      wireCancel($('#panel-buildings', root), (order) => `${at}/build-queue/${id(order)}/cancel`, reload);
      wireCancel($('#panel-units', root), (order) => `${at}/unit-queue/${id(order)}/cancel`, reload);
      wireUnitForms($('#panel-units', root), units, (shipType, quantity) => sendOnce(`${at}/units`, { shipType, quantity }), reload);
      if (phalanx) wirePhalanx(root, moon, at, reload);
      if (moon.hasJumpGate) wireGate(root, moon, at, reload);
      drawForecasts(root);
      startCountdowns(root, soon(reloadView));
      finishOrders(root);
    } catch (error) { if (current()) failure(root, error, reload); }
  }

  /** Why a building cannot be ordered on a moon, from the code and facts of the gateway. */
  function moonRefusal(code, { limit, missingRequirements = [] } = {}) {
    const text = {
      needs_lunar_base: () => t('gameplay.moons.needs_base'), lunar_base_complete: () => t('gameplay.moons.base_complete', { level: numeric(limit) }),
      no_free_field: () => t('gameplay.moons.no_field', { count: numeric(limit) }), on_vacation: () => t('gameplay.moons.vacation'),
      missing_requirements: () => listFormat.format(missingRequirements.map(requirementText)), unavailable: () => t('gameplay.moons.unavailable')
    }[code];
    return text ? text() : '';
  }

  const lockedPart = (symbol, title, text) => `<section class="panel empty-page">${icon(symbol)}<h2>${escapeHtml(title)}</h2><p>${escapeHtml(text)}</p></section>`;
  const waitLine = (seconds, ready) => (numeric(seconds) > 0
    ? `<p class="play-note">${icon('clock')}<span>${escapeHtml(t('gameplay.moons.ready_in'))} <time data-ends="${serverNow() + numeric(seconds) * 1000}">${escapeHtml(formatDuration(seconds))}</time></span></p>`
    : `<p class="play-note is-good">${icon('check')}<span>${escapeHtml(ready)}</span></p>`);

  function phalanxPanel(moon, level, scans, target) {
    const reach = level * level - 1;
    const field = (name, label, value) => `<div class="field"><label for="scan-${name}">${escapeHtml(label)}</label><input id="scan-${name}" name="${name}" type="number" inputmode="numeric" min="1" step="1" value="${escapeHtml(value ?? '')}" required aria-describedby="scan-${name}-error"><p class="field-error" id="scan-${name}-error" hidden></p></div>`;
    return `<div class="columns"><section class="panel"><h2>${escapeHtml(t('gameplay.moons.scan'))}</h2><p>${escapeHtml(t('gameplay.moons.scan_reach', { galaxy: moon.galaxy, from: Math.max(1, moon.system - reach), to: moon.system + reach }))}</p>${waitLine(moon.phalanxReadyInSeconds, t('gameplay.moons.phalanx_ready'))}<form method="post" id="scan-form" class="scan-form" novalidate><div class="target-row">${field('system', t('gameplay.galaxy.system'), target?.system ?? moon.system)}${field('position', t('gameplay.galaxy.position'), target?.position)}</div><button type="submit">${icon('phalanx')}<span>${escapeHtml(t('gameplay.moons.scan'))}</span></button><p class="form-feedback" role="status"></p></form><div id="scan-result" aria-live="polite"></div></section>
      <section class="panel">${dataTable({ caption: t('gameplay.moons.scans'), rows: scans, empty: t('gameplay.moons.no_scans'), columns: [
        { label: t('gameplay.fleet.target'), html: (scan) => galaxyLink(scan.target) },
        { label: t('gameplay.moons.seen'), number: true, value: (scan) => formatNumber(scan.movements) },
        { label: t('gameplay.moons.time'), html: (scan) => moment(scan.scannedAt) }
      ] })}</section></div>`;
  }

  function wirePhalanx(root, moon, at, reload) {
    const form = $('#scan-form', root);
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      withButtonLock($('[type="submit"]', form), async () => {
        try {
          const scan = await send(`${at}/phalanx`, { targetGalaxy: moon.galaxy, targetSystem: numeric(form.elements.system.value), targetPosition: numeric(form.elements.position.value) });
          feedback(form, '');
          root._scan = scan;
          reload();
        } catch (error) { feedback(form, error.message, true); }
      });
    });
    if (root._scan) drawScan(root, root._scan);
  }

  function drawScan(root, scan) {
    const target = $('#scan-result', root);
    if (!target) return;
    target.innerHTML = `<h3>${escapeHtml(t('gameplay.moons.scan_of', { place: place(scan.target) }))}</h3>${scan.movements.length ? `<ul class="scan-list">${scan.movements.map((move) => `<li>${icon(MISSIONS[move.mission] ? `m-${move.mission}` : 'fleet')}<div><strong>${escapeHtml(missionName(move.mission))}</strong>${move.returning ? ` <span class="status-chip">${escapeHtml(fleetStatus('returning'))}</span>` : ''}<small>${place(move.origin)} → ${place(move.destination)}</small></div><div class="movement-time">${move.arrivesAt ? `<small>${escapeHtml(t('gameplay.fleet.arrives'))}</small> ${escapeHtml(shortMoment(move.arrivesAt))}` : ''}${move.returnsAt ? `<br><small>${escapeHtml(t('gameplay.fleet.returns'))}</small> ${escapeHtml(shortMoment(move.returnsAt))}` : ''}</div></li>`).join('')}</ul>` : emptyState(t('gameplay.moons.nothing_seen'))}<p class="field-hint">${escapeHtml(t('gameplay.moons.scan_note', { seconds: numeric(scan.timeErrorSeconds), cost: numeric(scan.deuteriumCost), left: numeric(scan.deuteriumLeft) }))}</p>`;
  }

  function gatePanel(moon, moons) {
    const others = moons.filter((item) => item.id !== moon.id && item.hasJumpGate);
    const ships = presentUnits(moon.ships).filter(([key]) => FLYING.includes(key));
    let body;
    if (!others.length) body = emptyState(t('gameplay.moons.no_second_gate'));
    else if (!ships.length) body = emptyState(t('gameplay.moons.no_ships'));
    else {
      body = `<form method="post" id="gate-form" novalidate><div class="field"><label for="gate-target">${escapeHtml(t('gameplay.moons.jump_to'))}</label><select id="gate-target" name="to">${others.map((item) => `<option value="${escapeHtml(item.id)}">${escapeHtml(item.name)} ${place(item)}${numeric(item.jumpGateReadyInSeconds) > 0 ? ` · ${escapeHtml(t('gameplay.moons.gate_busy', { time: formatDuration(item.jumpGateReadyInSeconds) }))}` : ''}</option>`).join('')}</select></div><ul class="ship-grid">${ships.map(([key, count]) => `<li class="ship-tile"><span class="order-icon">${icon(`u-${key}`)}</span><label for="jump-${key}">${escapeHtml(unitName(key))}</label><button type="button" class="link-button" data-jump-all="${key}" aria-label="${escapeHtml(t('gameplay.fleet.all_named', { name: unitName(key), amount: count }))}">${escapeHtml(t('gameplay.fleet.available', { amount: count }))}</button><input id="jump-${key}" data-jump="${key}" type="number" inputmode="numeric" min="0" max="${count}" step="1" placeholder="0"></li>`).join('')}</ul><button type="submit">${icon('gate')}<span>${escapeHtml(t('gameplay.moons.jump'))}</span></button><p class="form-feedback" role="status"></p></form>`;
    }
    return `<section class="panel"><h2>${escapeHtml(t('gameplay.moons.gate'))}</h2><p>${escapeHtml(t('gameplay.moons.gate_text'))} ${escapeHtml(t('gameplay.moons.gate_resources'))}</p>${waitLine(moon.jumpGateReadyInSeconds, t('gameplay.moons.gate_ready'))}${body}</section>`;
  }

  function wireGate(root, moon, at, reload) {
    const form = $('#gate-form', root);
    if (!form) return;
    $$('[data-jump-all]', form).forEach((button) => button.addEventListener('click', () => {
      const input = $(`[data-jump="${button.dataset.jumpAll}"]`, form);
      input.value = input.max;
    }));
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const ships = Object.fromEntries($$('[data-jump]', form).map((input) => [camel(input.dataset.jump), Math.floor(numeric(input.value))]).filter(([, count]) => count > 0));
      if (!sum(ships)) return feedback(form, t('gameplay.fleet.pick_ships'), true);
      withButtonLock($('[type="submit"]', form), async () => {
        try {
          const jump = await send(`${at}/jump-gate`, { toMoonId: numeric(form.elements.to.value), ships });
          form.reset();
          notify({ tone: 'good', id: 'gate', text: t('gameplay.moons.jumped', { count: sum(jump.ships), time: formatDuration(jump.cooldownSeconds) }) });
          reload();
        } catch (error) { feedback(form, error.message, true); }
      });
    });
  }
