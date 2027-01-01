
  // --- Fleets ---------------------------------------------------------------

  /**
   * Missions a player can choose, with the targets they can have. Several
   * players attack together from the panel of joint attacks (joint.js).
   */
  const MISSIONS = {
    transport: { kinds: ['planet', 'moon'] },
    deploy: { kinds: ['planet', 'moon'] },
    attack: { kinds: ['planet', 'moon'] },
    espionage: { kinds: ['planet', 'moon'], needs: 'espionage_probe' },
    harvest: { kinds: ['debris'], needs: 'recycler' },
    colonize: { kinds: ['empty_coordinate'], needs: 'colony_ship' },
    expedition: { kinds: ['expedition_slot'] },
    destroy: { kinds: ['moon'], needs: 'deathstar' },
    acs_defend: { kinds: ['planet', 'moon'], holds: true }
  };
  // Accept the same alias as the dispatch API, keeping one mission in the form.
  function linkedMission(value) {
    if (value === 'recycle') return 'harvest';
    return Object.hasOwn(MISSIONS, value) ? value : 'transport';
  }
  /** How many a link to spy brings along, if there are so many. */
  const USUAL_PROBES = 5;
  /** The ships a link to a mission brings along, from those at the place. */
  const shipsToStart = (mission, present) => (mission === 'espionage' && numeric(present.espionage_probe) > 0
    ? { espionage_probe: Math.min(USUAL_PROBES, numeric(present.espionage_probe)) } : {});
  /** What is missing among the chosen ships, or nothing. */
  function missingShips(mission, chosen, present) {
    const needs = mission === 'harvest' && (numeric(chosen.salvager) || (!numeric(present.recycler) && numeric(present.salvager)))
      ? 'salvager' : MISSIONS[mission]?.needs;
    if (needs && !numeric(chosen[needs]) && !numeric(present[needs])) return t('gameplay.fleet.needs_ship_none', { name: unitName(needs) });
    if (!sum(chosen)) return t('gameplay.fleet.pick_ships');
    return needs && !numeric(chosen[needs]) ? t('gameplay.fleet.needs_ship', { name: unitName(needs) }) : '';
  }
  const isFlying = (fleet) => ['outbound', 'holding', 'returning'].includes(fleet.status);
  const placeKind = (kind) => named(`gameplay.kind.${kind}`, kind);
  const fleetStatus = (status) => named(`gameplay.fleet_status.${status}`, status);

  /**
   * The id of an order. It stays the same while the answer to the same order is
   * unknown, so that sending it again can never send a second fleet.
   */
  const commands = (() => {
    let open = null;
    const fresh = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, '0')).join('');
    return {
      idFor(order) {
        const text = JSON.stringify(order);
        if (open?.text !== text) open = { text, id: fresh() };
        return open.id;
      },
      /** `error` is missing after a success. A refusal is an answer too. */
      settled(error) {
        if (!error || (error.status >= 400 && error.status < 500 && error.status !== 408 && error.status !== 429)) open = null;
      }
    };
  })();

  /**
   * Sends an order with its id. `seen` is what the player ordered it for, such
   * as the button with its level: once the page shows the next level, the same
   * building is another order.
   */
  async function sendOnce(path, body, seen = '') {
    const commandId = commands.idFor({ path, body, seen });
    try {
      const answer = await send(path, { ...body, commandId });
      commands.settled();
      return answer;
    } catch (error) {
      commands.settled(error);
      throw error;
    }
  }

  /** Which way it goes, always in words. */
  const DIRECTIONS = {
    outbound: ['dir-out', '', () => t('gameplay.direction.outward')], returning: ['m-return', 'good', () => t('gameplay.direction.returning')],
    holding: ['clock', 'warn', () => t('gameplay.direction.holding')], incoming: ['dir-in', 'danger', () => t('gameplay.direction.incoming')]
  };
  function directionChip(status) {
    const [symbol, tone, text] = DIRECTIONS[status];
    return `<span class="status-chip direction ${tone}">${icon(symbol)}${escapeHtml(text())}</span>`;
  }

  const routeEnd = (text, kind) => `<span class="route-end">${icon(kind === 'moon' ? 'moons' : kind === 'debris' ? 'debris' : 'planet')}<span class="sr-only">${escapeHtml(placeKind(kind))}</span>${escapeHtml(text)}</span>`;

  /** Staff who look at a player do not see the notices, but the rest. */
  const hiddenFromStaff = (error) => { if (error.code === 'read_only_view') return []; throw error; };

  /**
   * Hostile fleets and missiles on their way here. A fleet that turns back
   * leaves the list. Missiles cannot, so their notice stays true.
   */
  async function incomingAttacks() {
    const [incoming, notices] = await Promise.all([api('/api/fleet/incoming'), api('/api/notifications?limit=100').catch(hiddenFromStaff)]);
    const fleets = incoming.attacks.map((attack) => ({ ...attack, at: numeric(attack.arrivesAt), origins: attack.fleets.map((fleet) => fleet.origin) }));
    const missiles = notices.map((notice) => notice.metadata).filter((notice) => notice?.event === 'incoming_missiles' && numeric(notice.arrivesAt) > numeric(incoming.now))
      .map((notice) => ({ missiles: true, target: notice.target, ownTarget: true, at: numeric(notice.arrivesAt), origins: [notice.origin] }));
    return [...fleets, ...missiles].sort((a, b) => a.at - b.at);
  }
  function incomingItem(attack) {
    const { missiles } = attack;
    const count = attack.origins.length;
    const title = missiles ? t('gameplay.direction.missiles') : count > 1 ? t('gameplay.direction.hostile_joint', { count }) : t('gameplay.direction.hostile');
    return `<li class="movement is-incoming"><span class="order-icon mission-attack">${icon(missiles ? 'missiles' : 'm-attack')}</span><div class="movement-text"><strong>${escapeHtml(title)}</strong> ${directionChip('incoming')}${attack.ownTarget ? '' : `<small>${escapeHtml(t('gameplay.direction.at_ally'))}</small>`}</div><div class="movement-route"><span class="route-ends">${attack.origins.map((origin) => routeEnd(place(origin), origin.kind)).join('')}</span><span class="route-line" aria-hidden="true"></span>${routeEnd(place(attack.target), attack.target.kind)}</div><div class="movement-time"><time class="queue-time" data-ends="${attack.at * 1000}">${escapeHtml(formatDuration(Math.max(0, attack.at - serverNow() / 1000)))}</time><small>${escapeHtml(t('gameplay.fleet.there_at', { time: shortMoment(attack.at) }))}</small></div></li>`;
  }
  const incomingPanel = (attacks) => (attacks.length ? `<section class="panel incoming"><div class="panel-heading"><h2>${escapeHtml(t('gameplay.direction.title'))}</h2><span class="count-badge">${formatNumber(attacks.length)}</span></div><ul class="movements">${attacks.map(incomingItem).join('')}</ul></section>` : '');

  function movementItem(fleet, rules) {
    const back = fleet.status === 'returning';
    const from = fleet.status === 'outbound' ? fleet.departedAt : fleet.arrivesAt;
    const total = Math.max(1, numeric(fleet.phaseDueAt) - numeric(from));
    const left = Math.max(0, numeric(fleet.etaSeconds));
    const name = missionName(fleet.mission);
    return `<li class="movement${back ? ' is-back' : ''}" data-fleet="${escapeHtml(fleet.fleetId)}"><span class="order-icon mission-${escapeHtml(fleet.mission)}">${icon(missionIcon(fleet.mission))}</span><div class="movement-text"><strong>${escapeHtml(name)}</strong> ${directionChip(fleet.status)}<small>${escapeHtml(t('gameplay.fleet.ships', { count: numeric(fleet.totalShips) }))}</small></div><div class="movement-route">${routeEnd(fleet.origin, fleet.originKind)}<progress class="${back || fleet.status === 'outbound' ? 'flight-progress' : 'hold-progress'}" max="100" value="${Math.max(0, Math.min(100, (1 - left / total) * 100))}" aria-hidden="true"></progress>${routeEnd(fleet.destination, fleet.targetKind)}</div><div class="movement-time"><time class="queue-time" data-total="${total}" data-ends="${serverNow() + left * 1000}">${escapeHtml(formatDuration(left))}</time><small>${escapeHtml(t({ outbound: 'gameplay.fleet.there_at', holding: 'gameplay.fleet.leaves_at', returning: 'gameplay.fleet.home_at' }[fleet.status], { time: shortMoment(fleet.phaseDueAt) }))}</small></div><div class="movement-actions"><button type="button" class="secondary compact-button" data-details="${escapeHtml(fleet.fleetId)}" aria-label="${escapeHtml(t('gameplay.fleet.details_named', { mission: name, place: fleet.destination }))}">${escapeHtml(t('gameplay.details'))}</button>${fleet.status === 'outbound' && fleet.mission === 'attack' && !fleet.groupId && rules?.acsAttackEnabled !== false ? `<button type="button" class="secondary compact-button" data-together="${escapeHtml(fleet.fleetId)}" aria-label="${escapeHtml(t('gameplay.joint.open_named', { place: fleet.destination }))}">${escapeHtml(t('gameplay.joint.open'))}</button>` : ''}${fleet.status === 'outbound' || (fleet.status === 'holding' && fleet.mission === 'acs_defend') ? `<button type="button" class="secondary compact-button" data-recall="${escapeHtml(fleet.fleetId)}" aria-label="${escapeHtml(t('gameplay.fleet.recall_named', { mission: name, place: fleet.destination }))}">${escapeHtml(t('gameplay.fleet.recall'))}</button>` : ''}</div></li>`;
  }
  const movementList = (fleets, rules) => `<ul class="movements">${fleets.map((fleet) => movementItem(fleet, rules)).join('')}</ul>`;

  // The buttons of a movement work on every page that shows one.
  document.addEventListener('click', (event) => {
    const button = event.target.closest?.('[data-details], [data-recall]');
    if (!button) return;
    withButtonLock(button, () => (button.dataset.details ? showFleet(button.dataset.details) : recallFleet(button.dataset.recall)));
  });

  async function recallFleet(fleet) {
    const root = page?.root;
    const sure = await confirmAction({ title: t('gameplay.fleet.recall_title'), text: t('gameplay.fleet.recall_text'), confirm: t('gameplay.fleet.recall') });
    if (!sure) return;
    try {
      await send(`/api/fleet/${id(fleet)}/recall`);
      notify({ tone: 'good', id: 'fleet', text: t('gameplay.fleet.recalled') });
    } catch (error) { notify({ tone: 'danger', id: 'fleet', text: error.message }); }
    await afterFleetOrder(root);
  }

  /** What came of a flight, with the way to its report. */
  function flightResult(result) {
    if (!result) return '';
    const link = (path, label) => `<a href="${path}">${escapeHtml(label)}</a>`;
    if (result.mission === 'harvest' && result.collected) {
      // The return clears cargo. The stored result excludes supplies carried out.
      const collected = Object.fromEntries(Object.entries(result.collected).filter(([, amount]) => numeric(amount) > 0));
      return escapeHtml(t('social.notice.harvest_collected') + ' · ' + (sum(collected) ? amountsText(collected) : formatNumber(0)));
    }
    if (result.combatReportId) return link(`/reports?battle=${id(result.combatReportId)}`, t('gameplay.fleet.open_battle'))
      + (result.salvaged ? ' · ' + escapeHtml(unitName('salvager') + ' ' + amountsText(result.salvaged)) : '');
    if (result.espionageReportId) return link(`/reports?spy=${id(result.espionageReportId)}`, t('gameplay.fleet.open_spy'));
    const text = {
      probes_lost: () => t('gameplay.result.probes_lost'), returned_unresolved: () => t('gameplay.result.returned_unresolved'),
      turned_back: () => t('gameplay.result.turned_back'), moon_already_gone: () => t('gameplay.result.moon_already_gone')
    }[result.outcome];
    if (text) return escapeHtml(text());
    const expedition = expeditionSummary(result);
    if (expedition) return escapeHtml(expedition);
    if (result.mission === 'colonize') return escapeHtml(result.colonized ? t('gameplay.result.colonized') : t('gameplay.result.not_colonized'));
    return '';
  }

  async function showFleet(fleetId) {
    let fleet;
    let events;
    try { [fleet, events] = await Promise.all([api(`/api/fleet/${id(fleetId)}`), api(`/api/fleet/${id(fleetId)}/events`)]); }
    catch (error) { return notify({ tone: 'danger', id: 'fleet', text: error.message }); }
    const dialog = document.createElement('dialog');
    dialog.className = 'wide-dialog';
    dialog.setAttribute('aria-labelledby', 'fleet-title');
    const ships = Object.fromEntries((fleet.ships || []).map((ship) => [ship.shipType, ship.count]));
    const result = flightResult(fleet.result);
    dialog.innerHTML = `<div class="dialog-heading"><h2 id="fleet-title">${escapeHtml(t('gameplay.fleet.to', { mission: missionName(fleet.mission), place: fleet.destination }))}</h2><button type="button" class="tool" data-close autofocus aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></div>
      <dl class="facts"><div><dt>${escapeHtml(t('gameplay.fleet.state'))}</dt><dd>${escapeHtml(fleetStatus(fleet.status))}</dd></div><div><dt>${escapeHtml(t('gameplay.fleet.departed'))}</dt><dd>${moment(fleet.departedAt)}</dd></div><div><dt>${escapeHtml(t('gameplay.fleet.arrives'))}</dt><dd>${moment(fleet.arrivesAt)}</dd></div>${fleet.returnsAt ? `<div><dt>${escapeHtml(t('gameplay.fleet.returns'))}</dt><dd>${moment(fleet.returnsAt)}</dd></div>` : ''}<div><dt>${escapeHtml(t('gameplay.fleet.speed'))}</dt><dd>${escapeHtml(t('gameplay.percent', { percent: numeric(fleet.speedPercent) }))}</dd></div><div><dt>${escapeHtml(t('gameplay.fleet.fuel'))}</dt><dd>${formatNumber(fleet.fuelConsumed)}</dd></div></dl>
      ${result ? `<p class="callout">${result}</p>` : ''}
      <h3>${escapeHtml(t('gameplay.fleet.on_board'))}</h3>${unitTiles(ships, t('gameplay.fleet.no_ships'))}${sum(fleet.cargo) ? costList(fleet.cargo) : `<p class="field-hint">${escapeHtml(t('gameplay.fleet.no_cargo'))}</p>`}
      ${events.length ? `<h3>${escapeHtml(t('gameplay.fleet.log'))}</h3><ol class="timeline">${events.map((entry) => `<li>${moment(entry.occurredAt)}<span>${escapeHtml(named(`gameplay.fleet_event.${entry.eventType}`, entry.eventType))}</span></li>`).join('')}</ol>` : ''}`;
    document.body.append(dialog);
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    openDialog(dialog);
  }

  async function fleetState() {
    const [planets, moons, fleets, past, attacks, groups, rules] = await Promise.all([api('/api/planets'), api('/api/moons'), api('/api/fleet'), api('/api/fleet/past?limit=10'), incomingAttacks(), api('/api/acs'), jointRules()]);
    const places = planets.flatMap((planet) => {
      const moon = moons.find((item) => String(item.planetId) === String(planet.id));
      return [{ ...planet, key: `planet-${planet.id}`, kind: 'planet', planetId: planet.id }, ...(moon ? [{ ...moon, key: `moon-${moon.id}`, kind: 'moon', planetId: planet.id }] : [])];
    });
    return { places, fleets, past: past.fleets, attacks, groups, rules };
  }

  const movementPanels = ({ fleets, past, attacks, groups, rules }) => {
    const flying = fleets.filter(isFlying).sort((a, b) => a.phaseDueAt - b.phaseDueAt);
    return `${incomingPanel(attacks)}${jointPanel(groups, rules)}<section class="panel"><div class="panel-heading"><h2>${escapeHtml(t('gameplay.fleet.under_way'))}</h2>${flying.length ? `<span class="count-badge">${formatNumber(flying.length)}</span>` : ''}</div>${flying.length ? movementList(flying, rules) : emptyState(t('gameplay.fleet.none'))}</section>
      ${past.length ? `<details class="panel past-flights"><summary><h2>${escapeHtml(t('gameplay.fleet.past'))}</h2></summary>${dataTable({
        caption: t('gameplay.fleet.past_caption'), rows: past, empty: '', columns: [
          { label: t('gameplay.fleet.mission'), value: (fleet) => missionName(fleet.mission) },
          { label: t('gameplay.fleet.target'), value: (fleet) => fleet.destination },
          { label: t('gameplay.fleet.departed'), html: (fleet) => moment(fleet.departedAt) },
          { label: t('gameplay.fleet.ships_label'), number: true, value: (fleet) => formatNumber(fleet.totalShips) },
          { label: t('gameplay.details'), html: (fleet) => `<button type="button" class="secondary compact-button" data-details="${escapeHtml(fleet.fleetId)}" aria-label="${escapeHtml(t('gameplay.fleet.details_named', { mission: missionName(fleet.mission), place: fleet.destination }))}">${escapeHtml(t('gameplay.details'))}</button>` }
        ]
      })}</details>` : ''}`;
  };

  // Preserve controls, open history, and the live planet while flights arrive.
  // Match a flight by identity even when a faster one moves ahead of it.
  function patchFlightBoard(target, html) {
    const template = document.createElement('template');
    template.innerHTML = html;
    const key = node => {
      if (node.nodeType !== 1) return node.nodeName;
      const { fleet, joint, ship, pick, recall, together, details, jointInvite, jointJoin, jointDecline } = node.dataset;
      const identity = node.id || node.dataset.stationed || fleet || joint || ship || pick || recall || together || details || jointInvite || jointJoin || jointDecline;
      return [node.tagName, node.classList[0], identity, Object.keys(node.dataset).find(key => ['details', 'recall', 'together', 'jointInvite', 'jointJoin', 'jointDecline'].includes(key)), node.matches('[data-player-events]'),
        node.matches('.ship-tile') ? $('input', node).dataset.ship : '',
        node.matches('.panel') ? $('h2', node)?.textContent : ''].join(':');
    };
    function sync(parent, desired) {
      let cursor = parent.firstChild;
      const available = new Map();
      for (const child of parent.childNodes) {
        const name = key(child);
        if (!available.has(name)) available.set(name, []);
        available.get(name).push(child);
      }
      for (const next of [...desired.childNodes]) {
        const kept = available.get(key(next))?.shift();
        if (!kept) {
          parent.insertBefore(next, cursor);
          continue;
        }
        if (kept !== cursor) parent.insertBefore(kept, cursor);
        cursor = kept.nextSibling;
        if (kept.nodeType !== 1) {
          if (kept.nodeValue !== next.nodeValue) kept.nodeValue = next.nodeValue;
          continue;
        }
        if (kept.matches('[data-homeworld], [data-player-events], [data-daily-shortcut], #rename-planet-form, [data-pending="true"]')) continue;
        if (kept.isEqualNode(next)) continue;
        for (const attr of [...kept.attributes]) {
          if (!next.hasAttribute(attr.name) && attr.name !== 'open') kept.removeAttribute(attr.name);
        }
        for (const { name, value } of next.attributes) {
          if (kept.getAttribute(name) !== value) kept.setAttribute(name, value);
        }
        sync(kept, next);
      }
      while (cursor) {
        const removed = cursor;
        cursor = cursor.nextSibling;
        removed.remove();
      }
    }
    target._focus = describeFocus(target);
    sync(target, template.content);
    restoreFocus(target);
  }

  function fleetHeading(own, fleets) {
    pageHead.fill({
      place: own,
      facts: [['fleet', t('gameplay.fleet.under_way'), formatNumber(fleets.filter(isFlying).length)], ['shipyard', t('gameplay.overview.stationed'), formatNumber(sum(own.ships))]],
      action: { path: '/galaxy', label: t('page.galaxy') }
    });
  }

  function afterFleetOrder(root) {
    shell.refresh();
    if (!root?.isConnected || page?.root !== root) return;
    if (root._fleet) return refreshFleet(root);
    if (root.dataset.view === 'overview') return refreshOverview(root);
  }

  /** New movements and ship counts, without touching what the player is entering. */
  async function refreshFleet(root) {
    const current = root._fleet;
    if (!current || !root.isConnected) return;
    const ticket = current.refresh = {};
    const active = () => root.isConnected && root._fleet === current && current.refresh === ticket;
    try {
      const state = await fleetState();
      if (!active()) return;
      current.places = state.places;
      current.groups = state.groups;
      current.fleets = state.fleets;
      current.rules = state.rules;
      current.updateRules();
      const panel = $('#fleet-movements', root);
      patchFlightBoard(panel, movementPanels(state));
      startCountdowns(panel, soon(() => refreshFleet(root)));
      current.checkGroup();
      current.drawCounts();
    } catch (error) {
      if (active()) notify({ tone: 'warn', id: 'fleet-refresh', text: error.message });
    }
  }

  async function loadFleet(root) {
    const reload = () => loadFleet(root);
    root._fleet?.stop();
    delete root._fleet;
    loading(root, t('gameplay.loading'));
    try {
      const { places, ...movements } = await fleetState();
      if (!places.length) throw new Error(t('gameplay.no_colony'));
      const wanted = query();
      const target = parsePlace(wanted.get('to'));
      const from = places.find((item) => item.key === wanted.get('from')) || places.find((item) => item.key === `planet-${root.dataset.selectedPlanet}`) || places[0];
      const system = await api(`/api/galaxy/${numeric(from.galaxy)}/${numeric(from.system)}`);
      const mission = linkedMission(wanted.get('mission'));
      const targets = places.map((item) => `<option value="${placeKey(item)}|${item.kind}" dir="auto">${escapeHtml(item.name)} ${place(item)}${item.kind === 'moon' ? ` · ${escapeHtml(placeKind('moon'))}` : ''}</option>`).join('');
      const number = (name, label, value, extra = '') => `<div class="field"><label for="fleet-${name}">${escapeHtml(label)}</label><input id="fleet-${name}" name="${name}" type="number" inputmode="numeric" min="0" step="1" value="${escapeHtml(value)}" ${extra}></div>`;
      root.innerHTML = `
        <div id="fleet-stationed"></div>
        <div id="fleet-movements">${movementPanels(movements)}</div>
        <form method="post" id="fleet-form" class="fleet-layout" novalidate>
          <div class="fleet-steps">
            <section class="panel"><div class="panel-heading"><h2>${escapeHtml(t('gameplay.fleet.ships_label'))}</h2><div class="button-row"><button type="button" class="secondary compact-button" id="fleet-all">${escapeHtml(t('gameplay.fleet.all'))}</button><button type="button" class="secondary compact-button" id="fleet-none">${escapeHtml(t('gameplay.fleet.clear'))}</button></div></div>
              <div class="field origin-field"><label for="fleet-origin">${escapeHtml(t('gameplay.fleet.from'))}</label><select id="fleet-origin" name="origin">${places.map((item) => `<option value="${escapeHtml(item.key)}"${item === from ? ' selected' : ''}>${escapeHtml(item.name)} ${place(item)}${item.kind === 'moon' ? ` · ${escapeHtml(placeKind('moon'))}` : ''}</option>`).join('')}</select></div>
              <ul class="ship-grid" id="ship-grid"></ul><p class="field-hint" id="no-ships" hidden>${escapeHtml(t('gameplay.fleet.none_here'))} <a href="/shipyard">${escapeHtml(t('page.shipyard'))}</a></p></section>
            <section class="panel"><h2>${escapeHtml(t('gameplay.fleet.where'))}</h2>
              <div id="joined-target" class="callout" role="status" hidden></div>
              <div id="free-target"><fieldset><legend>${escapeHtml(t('gameplay.fleet.mission'))}</legend><div class="mission-grid">${Object.keys(MISSIONS).map((name) => `<label class="mission-choice mission-${name}"${tipText(described(`gameplay.mission_about.${name}`))}><input type="radio" name="mission" value="${name}"${name === mission ? ' checked' : ''}>${icon(missionIcon(name))}<span>${escapeHtml(missionName(name))}</span></label>`).join('')}</div></fieldset>
              <p class="mission-about" id="mission-about" aria-live="polite"></p>
              <div class="target-row">${number('galaxy', t('gameplay.galaxy.galaxy'), target?.galaxy ?? from.galaxy, 'required')}${number('system', t('gameplay.galaxy.system'), target?.system ?? from.system, 'required')}${number('position', t('gameplay.galaxy.position'), target?.position ?? '', 'required')}<div class="field own-target"><label for="fleet-own">${escapeHtml(t('gameplay.fleet.own_target'))}</label><select id="fleet-own"><option value="">${escapeHtml(t('gameplay.fleet.choose'))}</option>${targets}</select></div></div>
              <fieldset id="kind-choice" class="segmented"><legend>${escapeHtml(t('gameplay.fleet.target'))}</legend>${['planet', 'moon'].map((kind) => `<label><input type="radio" name="kind" value="${kind}"${(wanted.get('kind') === 'moon') === (kind === 'moon') ? ' checked' : ''}><span>${icon(kind === 'moon' ? 'moons' : 'planet')}${escapeHtml(placeKind(kind))}</span></label>`).join('')}</fieldset>
              <div class="field hold-field" id="expedition-choice" hidden><label for="expedition-stay">${escapeHtml(t('gameplay.simulator.exp_stay'))}</label><input id="expedition-stay" name="explore" type="number" inputmode="numeric" min="0" max="48" step="1" value="0" disabled></div>
              <div class="field hold-field" id="hold-choice" hidden><label for="fleet-hold"></label><input id="fleet-hold" name="hold" type="number" inputmode="numeric" min="1" step="1"></div></div></section>
            <section class="panel"><h2>${escapeHtml(t('gameplay.fleet.cargo'))}</h2><div class="cargo-row">${['metal', 'crystal', 'deuterium'].map((name) => `<div class="field resource-${name}"><label for="fleet-${name}">${icon(name)}${escapeHtml(RESOURCE_LABELS[name]())}</label><div class="with-button"><input id="fleet-${name}" name="${name}" type="number" inputmode="numeric" min="0" step="1" value="${Math.floor(numeric(wanted.get(name))) || ''}" placeholder="0"><button type="button" class="secondary compact-button" data-load="${name}" aria-label="${escapeHtml(t('gameplay.fleet.load_named', { name: RESOURCE_LABELS[name]() }))}">${escapeHtml(t('gameplay.fleet.load'))}</button></div></div>`).join('')}</div>
              <div class="field speed-field"><label for="fleet-speed">${escapeHtml(t('gameplay.fleet.speed'))} <output for="fleet-speed" id="fleet-speed-text"></output></label><input id="fleet-speed" name="speed" type="range" min="10" max="100" step="10" value="100"></div></section>
          </div>
          <aside class="panel fleet-summary" aria-labelledby="summary-title"><h2 id="summary-title">${escapeHtml(t('gameplay.fleet.summary'))}</h2><div id="flight-plan"></div><p class="form-feedback" role="status"></p><button type="submit" class="wide">${icon('fleet')}<span>${escapeHtml(t('gameplay.fleet.send'))}</span></button></aside>
        </form>`;
      const form = $('#fleet-form', root);
      const state = { places, groups: movements.groups, rules: movements.rules, group: null, suggests: wanted.has('mission') && !wanted.get('join'), outside: numeric(system.positions) + 1, stop: () => { window.clearInterval(state.clock); window.clearTimeout(state.timer); } };
      root._fleet = state;
      state.fleets = movements.fleets;
      whenLeft(root, () => state.stop());
      wireFleetForm(root, form, state);
      startCountdowns($('#fleet-movements', root), soon(() => refreshFleet(root)));
      finish(root);
      if (wanted.get('join')) state.joinIn(wanted.get('join'));
    } catch (error) { failure(root, error, reload); }
  }

  const holdMinutes = (rules) => Math.floor(numeric(rules.acsMaxHoldSeconds) / 60);
  function defenceProblem(minutes, rules) {
    if (rules.unavailable) return t('gameplay.joint.unavailable');
    if (!rules.acsDefendEnabled) return t('refusals.acs_defend_disabled');
    const limit = holdMinutes(rules);
    return Number.isInteger(minutes) && minutes >= 1 && minutes <= limit ? '' : t('gameplay.fleet.pick_hold', { limit });
  }

  function wireFleetForm(root, form, state) {
    const fields = form.elements;
    const plan = $('#flight-plan', form);
    let round = 0;
    let flight = null;

    const origin = () => state.places.find((item) => item.key === fields.origin.value) || state.places[0];
    const counts = () => $$('[data-ship]', form).map((input) => ({ key: input.dataset.ship, count: Math.floor(numeric(input.value)) })).filter((ship) => ship.count > 0);
    const kindOf = () => {
      const { kinds } = MISSIONS[fields.mission.value];
      return kinds.length > 1 ? fields.kind.value : kinds[0];
    };

    const missionOf = () => (state.group ? 'acs_join' : fields.mission.value);

    /** The order as the server wants it, without its id. A joint attack knows its target. */
    function order() {
      const from = origin();
      const fleet = {
        sourceKind: from.kind, originPlanetId: String(from.planetId), ...(from.kind === 'moon' ? { originMoonId: String(from.id) } : {}),
        ships: counts().map((ship) => ({ shipType: camel(ship.key), count: ship.count })),
        cargo: Object.fromEntries(['metal', 'crystal', 'deuterium'].map((name) => [name, Math.floor(numeric(fields[name].value))])),
        speedPercent: numeric(fields.speed.value)
      };
      if (state.group) return fleet;
      const mission = missionOf();
      return {
        ...fleet, mission,
        targetKind: kindOf(), targetGalaxy: Math.floor(numeric(fields.galaxy.value)), targetSystem: Math.floor(numeric(fields.system.value)), targetPosition: Math.floor(numeric(fields.position.value)),
        holdSeconds: mission === 'expedition' ? numeric(fields.explore.value) * 3600 : MISSIONS[mission].holds ? numeric(fields.hold.value) * 60 : 0
      };
    }
    const path = (action) => (state.group ? `/api/acs/${id(state.group.groupId)}/${action === 'send' ? 'join' : action}` : `/api/fleet/${action}`);

    /** What is still missing before the server can be asked. */
    function problem(wanted) {
      const missing = missingShips(missionOf(), Object.fromEntries(counts().map((ship) => [ship.key, ship.count])), Object.fromEntries(presentUnits(origin().ships)));
      if (state.group) return jointBlock(state.group, state.rules) || missing;
      if (wanted.mission === 'expedition' && (!fields.explore.validity.valid || fields.explore.value === '')) return t('gameplay.simulator.exp_stay');
      if (MISSIONS[wanted.mission].holds) {
        const problem = defenceProblem(numeric(fields.hold.value), state.rules);
        if (problem) return problem;
      }
      if (missing) return missing;
      if (!wanted.targetGalaxy || !wanted.targetSystem || !wanted.targetPosition) return t('gameplay.fleet.pick_target');
      return '';
    }

    /** The clock runs on: a fleet sent later arrives later. */
    function drawClock() {
      if (!flight || !plan.isConnected) return;
      const now = serverNow() / 1000 + flight.offset;
      if (state.group && flight.latestDepartureAt && now > flight.latestDepartureAt) {
        flight = null;
        plan.removeAttribute('data-ready');
        plan.innerHTML = `<p class="plan-hint is-error">${escapeHtml(t('gameplay.joint.missed'))}</p>`;
        return;
      }
      const times = flightTimes(flight, now);
      const arrival = $('[data-arrival]', plan);
      if (arrival) arrival.textContent = shortMoment(times.arrival);
      const back = $('[data-return]', plan);
      if (back) back.textContent = shortMoment(times.back);
    }

    async function drawPlan() {
      const mine = ++round;
      const wanted = order();
      const missing = problem(wanted);
      plan.removeAttribute('data-ready');
      if (missing) {
        plan.setAttribute('aria-busy', 'false');
        flight = null;
        plan.innerHTML = `<p class="plan-hint">${icon('info')}<span>${escapeHtml(missing)}</span></p>`;
        return;
      }
      plan.setAttribute('aria-busy', 'true');
      const chance = wanted.mission === 'destroy'
        ? captureApi(`/api/moons/destroy-chance?galaxy=${wanted.targetGalaxy}&system=${wanted.targetSystem}&position=${wanted.targetPosition}&deathstars=${counts().find((ship) => ship.key === 'deathstar')?.count ?? 1}`) : null;
      const [answer, odds] = await Promise.all([captureApi(path('preview'), { method: 'POST', body: jsonBody(wanted) }), chance]);
      if (mine !== round) return;
      plan.setAttribute('aria-busy', 'false');
      if (!answer.ok) {
        flight = null;
        plan.innerHTML = `<p class="plan-hint is-error">${icon('warning')}<span>${escapeHtml(answer.error)}</span></p>`;
        return;
      }
      const trip = answer.value;
      flight = { ...trip, offset: numeric(trip.now) - serverNow() / 1000 };
      const row = (symbol, label, value) => `<div>${icon(symbol)}<dt>${escapeHtml(label)}</dt><dd>${value}</dd></div>`;
      plan.innerHTML = `<p class="arrival"><span>${escapeHtml(t('gameplay.fleet.arrives'))}</span><strong data-arrival></strong><small>${escapeHtml(t('gameplay.fleet.after', { time: formatDuration(flightTimes(trip, trip.now).arrival - trip.now) }))}</small></p><dl class="plan-facts">${trip.returnsAt ? row('m-return', t('gameplay.fleet.back_at'), '<span data-return></span>') : row('m-deploy', t('gameplay.fleet.back_at'), escapeHtml(t('gameplay.fleet.stays')))}${trip.latestDepartureAt ? row('clock', t('gameplay.joint.latest_departure'), escapeHtml(shortMoment(trip.latestDepartureAt))) : ''}${row('deuterium', t('gameplay.fleet.fuel'), formatNumber(trip.fuelRequired))}${row('m-transport', t('gameplay.fleet.free_cargo'), escapeHtml(t('gameplay.of', { amount: numeric(trip.freeCargo), total: numeric(trip.cargoCapacity) })))}${row('galaxy', t('gameplay.fleet.distance'), formatNumber(trip.distance))}${odds?.ok ? row('m-destroy', t('gameplay.fleet.destroy_chance'), escapeHtml(t('gameplay.percent', { percent: numeric(odds.value.destroyChancePercent) }))) + row('u-deathstar', t('gameplay.fleet.deathstar_risk'), escapeHtml(t('gameplay.percent', { percent: numeric(odds.value.deathstarLossPercent) }))) : ''}</dl>`;
      if (trip.blackHolePercent > 0) {
        plan.insertAdjacentHTML('beforeend', `<p class="plan-hint is-error">${icon('warning')}<span>${escapeHtml(t('gameplay.simulator.exp_risk', { percent: trip.blackHolePercent }))}</span></p>`);
      }
      plan.dataset.ready = 'true';
      drawClock();
    }
    const plansSoon = () => {
      ++round;
      flight = null;
      plan.removeAttribute('data-ready');
      plan.setAttribute('aria-busy', 'true');
      window.clearTimeout(state.timer);
      state.timer = window.setTimeout(drawPlan, 250);
    };

    // Keep launch controls independent of the optional shipyard stats read.
    // A moon and its planet share research and the same in-flight request.
    const specs = new Map();
    function drawStationed(from, present) {
      const panel = $('#fleet-stationed', root);
      const render = options => {
        if (!root.isConnected || root._fleet !== state || origin() !== from) return;
        const byKey = new Map(options.map(option => [ruleKey(option.shipType), option]));
        patchFlightBoard(panel, defenceInventory(present, byKey, from));
        for (const button of $$('[data-thing]', panel)) {
          const option = byKey.get(button.dataset.thing.slice(2));
          if (option?.stats) unitDetails.set(button.closest('li'), { option, options, held: body => body.ships });
        }
      };
      if (!present.size) return render([]);
      const key = from.planetId;
      let entry = specs.get(key);
      if (!entry || (!entry.pending && performance.now() >= entry.expires)) {
        entry = { options: entry?.options || [] };
        specs.set(key, entry);
        entry.pending = api(`/api/shipyard/${id(key)}/build-options?locked=true`).then(options => {
          entry.options = options;
          entry.expires = performance.now() + 30000;
          entry.pending = null;
          const latest = entry.latest;
          entry.latest = null;
          latest?.(options);
        }).catch(() => specs.delete(key));
      }
      render(entry.options);
      if (entry.pending) entry.latest = render;
    }

    /** The ships of the chosen place. Entered numbers stay. */
    state.drawCounts = () => {
      const from = origin();
      const present = new Map(presentUnits(from.ships));
      const typed = new Map($$('[data-ship]', form).map((input) => [input.dataset.ship, input.value]));
      if (state.suggests) Object.entries(shipsToStart(missionOf(), Object.fromEntries(present))).forEach(([key, count]) => typed.set(key, count));
      const grid = $('#ship-grid', form);
      fleetHeading(from, state.fleets);
      drawStationed(from, present);
      const shown = FLYING.filter((key) => present.has(key));
      patchFlightBoard(grid, shown.map((key) => `<li class="ship-tile"><span class="order-icon">${icon(`u-${key}`)}</span><label for="ship-${key}">${escapeHtml(unitName(key))}</label><button type="button" class="link-button" data-all="${key}" aria-label="${escapeHtml(t('gameplay.fleet.all_named', { name: unitName(key), amount: present.get(key) }))}">${escapeHtml(t('gameplay.fleet.available', { amount: present.get(key) }))}</button><input id="ship-${key}" data-ship="${key}" type="number" inputmode="numeric" min="0" max="${present.get(key)}" step="1" placeholder="0" value="${escapeHtml(typed.get(key) ?? '')}"></li>`).join(''));
      $('#no-ships', form).hidden = shown.length > 0;
      plansSoon();
    };

    function drawMission() {
      const mission = fields.mission.value;
      const { rules } = state;
      const hint = described(`gameplay.mission_about.${mission}`);
      const defence = $('[name="mission"][value="acs_defend"]', form);
      defence.disabled = !rules.acsDefendEnabled;
      defence.closest('label').hidden = defence.disabled && !defence.checked;
      let extra = '';
      if (mission === 'acs_defend') {
        extra = rules.acsDefendEnabled ? t('gameplay.joint.defend_rules', { limit: rules.acsMaxHoldingFleets }) : defenceProblem(1, rules);
      } else if (mission === 'attack' && rules.acsAttackEnabled) {
        extra = t('gameplay.joint.rules', { limit: rules.acsMaxParticipants, percent: rules.acsMaxDelayPercent });
      }
      $('#mission-about', form).textContent = [hint, extra].filter(Boolean).join(' ');
      $('#kind-choice', form).hidden = MISSIONS[mission].kinds.length < 2;
      $('#expedition-choice', form).hidden = fields.explore.disabled = mission !== 'expedition';
      $('#hold-choice', form).hidden = !MISSIONS[mission].holds || !rules.acsDefendEnabled;
      // The place behind the last planet belongs to expeditions alone.
      if (mission === 'expedition') { fields.position.value = state.outside; } else if (fields.position.readOnly && numeric(fields.position.value) === state.outside) fields.position.value = '';
      fields.position.readOnly = mission === 'expedition';
    }
    state.updateRules = () => {
      const limit = holdMinutes(state.rules);
      fields.hold.max = limit;
      $('label[for="fleet-hold"]', form).textContent = t('gameplay.fleet.hold', { limit });
      drawMission();
    };
    /** The form for a fleet that joins, or the usual one again. */
    function drawGroup() {
      const { group } = state;
      const joined = $('#joined-target', form);
      $('#free-target', form).hidden = Boolean(group);
      joined.hidden = !group;
      const blocked = group && jointBlock(group, state.rules);
      patchFlightBoard(joined, group ? (blocked ? `<p>${escapeHtml(blocked)}</p>` : `<p><strong>${escapeHtml(t('gameplay.joint.joining', { place: place(group.target), kind: placeKind(group.target.kind) }))}</strong><br>${escapeHtml(t('gameplay.joint.joining_text', { time: shortMoment(group.arrivesAt), latest: shortMoment(group.latestArrivalAt) }))}</p>`) + `<button type="button" class="secondary compact-button" data-leave>${escapeHtml(t('gameplay.joint.leave_form'))}</button>` : '');
      $('[type="submit"] span', form).textContent = group ? t('gameplay.joint.join') : t('gameplay.fleet.send');
      plansSoon();
    }
    state.joinIn = (wanted) => {
      state.group = { groupId: wanted };
      state.checkGroup();
      form.scrollIntoView({ block: 'start' });
      fields.origin.focus({ preventScroll: true });
    };
    /** Times of the group can have moved, and it can be over. */
    state.checkGroup = () => {
      if (!state.group) return;
      const { groupId } = state.group;
      // A stale invitation must never turn a prepared join into an ordinary launch.
      state.group = state.groups.find((group) => String(group.groupId) === String(groupId) && group.role === 'invited') || { groupId, expired: true };
      drawGroup();
    };
    const drawSpeed = () => { $('#fleet-speed-text', form).textContent = t('gameplay.percent', { percent: numeric(fields.speed.value) }); };

    form.addEventListener('input', (event) => {
      feedback(form, '');
      // From here on the player decides which ships fly.
      if (event.target.dataset.ship || event.target.name === 'mission') state.suggests = false;
      if (event.target.name === 'origin') {
        $$('[data-ship]', form).forEach((input) => { input.value = ''; });
        return state.drawCounts();
      }
      if (event.target.name === 'mission') drawMission();
      if (event.target.name === 'speed') drawSpeed();
      plansSoon();
    });
    $('#fleet-own', form).addEventListener('change', (event) => {
      if (!event.target.value) return;
      const [at, kind] = event.target.value.split('|');
      const { galaxy, system, position } = parsePlace(at);
      Object.assign(fields.galaxy, { value: galaxy });
      fields.system.value = system;
      fields.position.value = position;
      fields.kind.value = kind;
      plansSoon();
    });
    form.addEventListener('click', (event) => {
      const button = event.target.closest('button');
      if (!button) return;
      const fill = (input, all) => { input.value = all ? input.max : ''; state.suggests = false; };
      if (button.dataset.all) fill($(`[data-ship="${button.dataset.all}"]`, form), true);
      else if (button.id === 'fleet-all' || button.id === 'fleet-none') $$('[data-ship]', form).forEach((input) => fill(input, button.id === 'fleet-all'));
      else if (button.dataset.load) loadCargo(button.dataset.load);
      else if (button.hasAttribute('data-leave')) { state.group = null; drawGroup(); }
      else return;
      plansSoon();
    });

    /** As much as is there and fits beside the other cargo and the fuel. */
    function loadCargo(name) {
      const from = origin();
      const others = ['metal', 'crystal', 'deuterium'].filter((other) => other !== name).reduce((total, other) => total + numeric(fields[other].value), 0);
      const fuel = numeric(flight?.fuelRequired);
      const here = Math.max(0, Math.floor(numeric(from[name])) - (name === 'deuterium' ? fuel : 0));
      const room = flight ? Math.max(0, numeric(flight.freeCargo) + numeric(fields[name].value)) : 0;
      if (!flight) return feedback(form, t('gameplay.fleet.load_needs_plan'), true);
      fields[name].value = Math.min(here, room, Math.max(0, numeric(flight.cargoCapacity) - others));
    }

    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const wanted = order();
      const missing = problem(wanted);
      if (missing) return feedback(form, missing, true);
      if (state.group) {
        drawClock();
        if (!flight || !plan.hasAttribute('data-ready')) {
          const busy = plan.getAttribute('aria-busy') === 'true';
          return feedback(form, busy ? t('gameplay.loading') : plan.textContent, true);
        }
      }
      withButtonLock($('[type="submit"]', form), async () => {
        feedback(form, '');
        try {
          const answer = await send(path('send'), { ...wanted, commandId: commands.idFor({ ...wanted, group: state.group?.groupId }) });
          commands.settled();
          notify({ tone: 'good', id: 'fleet', title: t('gameplay.fleet.sent'), text: t('gameplay.fleet.sent_text', { mission: missionName(answer.fleet.mission), place: answer.fleet.destination, time: shortMoment(answer.fleet.arrivesAt) }) });
        } catch (error) {
          commands.settled(error);
          return feedback(form, error.message, true);
        }
        if (!form.isConnected || state !== root._fleet) return shell.refresh();
        state.suggests = false;
        [...$$('[data-ship]', form), fields.metal, fields.crystal, fields.deuterium].forEach((input) => { input.value = ''; });
        if (state.group) { state.group = null; drawGroup(); }
        plansSoon();
        await afterFleetOrder(root);
      });
    });

    state.clock = window.setInterval(drawClock, 1000);
    state.updateRules();
    fields.hold.value = Math.min(60, holdMinutes(state.rules));
    drawSpeed();
    state.drawCounts();
  }
