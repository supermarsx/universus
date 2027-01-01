
  // --- Galaxy ---------------------------------------------------------------

  /** The same identity and status in the system list and the selected orbit. */
  function galaxyPlayer(slot) {
    if (!slot.occupant) return '';
    const tag = slot.allianceTag ? `<bdi class="slot-alliance">[${escapeHtml(slot.allianceTag)}]</bdi>` : '';
    const you = slot.isOwn ? `<span class="status-chip good">${icon('account')}${escapeHtml(t('gameplay.galaxy.yours'))}</span>` : '';
    const away = slot.isVacation ? tipWord(`<span class="status-chip warn">${icon('vacation')}${escapeHtml(t('gameplay.galaxy.on_vacation'))}</span>`, tipText(t('tooltips.vacation'))) : '';
    const name = playerName(slot.occupant);
    const identity = slot.playerId ? `<button type="button" class="link-button player-link" data-orbit-player="${Number(slot.playerId)}" aria-haspopup="dialog"${slot.isOwn ? ' data-self' : ''}>${name}</button>` : name;
    return `<span class="slot-player">${tag}${identity}${you}${away}</span>`;
  }

  // Fetch only the selected player's public card, never their private intel.
  function galaxyProfile(root) {
    let dialog;
    async function show(event) {
      const button = event.target.closest('[data-orbit-player]');
      if (!button || dialog?.open) return;
      const who = button.dataset.orbitPlayer;
      const card = document.createElement('dialog');
      dialog = card;
      card.className = 'orbit-profile';
      card.setAttribute('aria-label', button.textContent);
      card.innerHTML = `<div class="panel-heading"><div data-identity>${escapeHtml(button.textContent)}</div>
        <button type="button" class="tool" data-close aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></div>
        <p role="status">${escapeHtml(t('gameplay.loading'))}</p>
        <div class="button-row"><a class="button secondary compact" href="/players?id=${id(who)}">${escapeHtml(t('page.players'))}</a></div>`;
      card.addEventListener('close', () => card.remove(), { once: true });
      root.append(card);
      openDialog(card);
      const result = await captureApi('/api/users/' + id(who) + '/profile');
      if (!card.isConnected || !card.open) return;
      const status = $('[role="status"]', card);
      if (!result.ok) { status.textContent = result.error; return; }
      const player = result.value;
      $('[data-identity]', card).innerHTML = mentionIdentity({ name: player.username, rank: player.ranks?.total,
        allianceTag: player.alliance?.tag, avatar: player.avatar, badges: player.badges }, true);
      status.textContent = [player.scores?.total != null ? t('social.points') + ' · ' + formatNumber(player.scores.total) : '',
        player.onVacation ? t('social.on_vacation') : ''].filter(Boolean).join(' · ');
      if (!button.hasAttribute('data-self')) $('.button-row', card).insertAdjacentHTML('beforeend',
        `<a class="button compact" href="/messages?to=${id(player.username)}">${icon('messages')}${escapeHtml(t('social.profile.write'))}</a>`);
      finish(card);
    }
    root.addEventListener('click', show);
    return () => { root.removeEventListener('click', show); if (dialog?.open) dialog.close(); };
  }

  /** What a player can send to a place, as links into the fleet form. */
  function placeActions(slot, at, canDefend = false) {
    const to = placeKey(at);
    const fly = (mission, kind) => ({ symbol: `m-${mission}`, label: missionName(mission), path: `/fleet?mission=${mission}&to=${to}&kind=${kind}` });
    const actions = [];
    if (slot.occupant || slot.isOwn) {
      if (slot.isOwn) actions.push(fly('transport', 'planet'), fly('deploy', 'planet'));
      else if (!slot.isVacation && !canDefend) {
        actions.push(fly('espionage', 'planet'), fly('attack', 'planet'), fly('transport', 'planet'), { symbol: 'missiles', label: t('gameplay.galaxy.missiles'), path: `/missiles?to=${to}` });
        if (slot.moon) actions.push(
          { ...fly('espionage', 'moon'), label: `${missionName('espionage')} · ${placeKind('moon')}`, symbol: 'u-espionage_probe' },
          { ...fly('attack', 'moon'), label: t('gameplay.galaxy.attack_moon'), symbol: 'moons' },
          fly('destroy', 'moon')
        );
      }
      if (canDefend && !slot.isVacation) {
        if (!slot.isOwn) actions.push(fly('transport', 'planet'));
        actions.push({ ...fly('acs_defend', 'planet'), symbol: 'defences' });
        if (slot.moon) actions.push({ ...fly('acs_defend', 'moon'), symbol: 'moons', label: t('gameplay.joint.defend_moon') });
      }
    } else if (!slot.planetName) actions.push(fly('colonize', 'planet'));
    if (numeric(slot.debrisMetal) + numeric(slot.debrisCrystal) + numeric(slot.debrisDeuterium) > 0) actions.push(fly('harvest', 'debris'));
    return actions;
  }

  async function defenceTags(rules) {
    const alliance = await ownAlliance();
    if (!alliance) return [];
    const pacts = rules.acsPactsEnabled ? (await api('/api/alliance/diplomacy')).pacts : [];
    return [alliance.tag, ...pacts.map((pact) => pact.tag)];
  }

  async function loadGalaxy(root) {
    const reload = () => loadGalaxy(root);
    root._map?.stop();
    delete root._map;
    loading(root, t('gameplay.loading'));
    try {
      const { planet, planets } = await chosenPlanet(root);
      const [galaxies, moons, rules, me] = await Promise.all([api('/api/galaxy'), api('/api/moons'), jointRules(), api('/api/users/me')]);
      pageHead.fill({
        place: planet, action: { path: '/fleet', label: t('gameplay.overview.send_fleet') },
        facts: [['planet', t('gameplay.overview.colonies'), formatNumber(planets.length)], ['moons', t('page.moons'), formatNumber(moons.length)]]
      });
      const wanted = query();
      const asked = parsePlace(wanted.get('at')) || (numeric(wanted.get('galaxy')) && numeric(wanted.get('system')) ? { galaxy: numeric(wanted.get('galaxy')), system: numeric(wanted.get('system')), position: 0 } : null);
      const here = root._place || asked || { galaxy: planet.galaxy, system: planet.system, position: 0 };
      const number = (name, label, value, most) => `<div class="field"><label for="${name}-num">${escapeHtml(label)}</label><input id="${name}-num" name="${name}" type="number" inputmode="numeric" min="1" max="${most}" step="1" value="${numeric(value)}" required></div>`;
      const tab = (name, label, selected) => `<button type="button" class="tab" role="tab" id="tab-${name}" aria-controls="panel-${name}" aria-selected="${selected}" data-tab="${name}">${escapeHtml(label)}</button>`;
      root.innerHTML = `
        <form method="post" id="galaxy-controls" class="toolbar galaxy-controls" novalidate>
          <button type="button" class="secondary" id="galaxy-prev" aria-label="${escapeHtml(t('gameplay.galaxy.previous'))}"><span class="turn-back">${icon('chevron')}</span></button>
          ${number('galaxy', t('gameplay.galaxy.galaxy'), here.galaxy, galaxies.length)}${number('system', t('gameplay.galaxy.system'), here.system, galaxies.find((item) => item.galaxy === numeric(here.galaxy))?.systems ?? 1)}
          <button type="button" class="secondary" id="galaxy-next" aria-label="${escapeHtml(t('gameplay.galaxy.next'))}"><span class="turn-on">${icon('chevron')}</span></button>
          <button type="submit">${escapeHtml(t('gameplay.galaxy.go'))}</button>
          <div class="field own-target"><label for="galaxy-own">${escapeHtml(t('gameplay.galaxy.own'))}</label><select id="galaxy-own"><option value="">${escapeHtml(t('gameplay.fleet.choose'))}</option>${planets.map((item) => `<option value="${placeKey(item)}">${escapeHtml(item.name)} ${place(item)}</option>`).join('')}</select></div>
        </form>
        <div class="galaxy-summary" id="galaxy-status" role="status" aria-atomic="true"></div>
        <div class="tabs" role="tablist" aria-label="${escapeHtml(t('page.galaxy'))}">${tab('system', t('gameplay.galaxy.system_map'), true)}${tab('stars', t('gameplay.galaxy.galaxy_map'), false)}${tab('colonies', t('gameplay.galaxy.colonies'), false)}${tab('debris', t('gameplay.galaxy.debris'), false)}${tab('addresses', t('gameplay.galaxy.addresses'), false)}</div>
        <div id="panel-system" role="tabpanel" aria-labelledby="tab-system"><div class="map-frame"><canvas id="system-map" aria-hidden="true"></canvas><button type="button" class="tip-word system-sun" hidden></button></div><div id="slot-choice" aria-live="polite"></div><section class="panel" id="system-list"></section></div>
        <div id="panel-stars" role="tabpanel" aria-labelledby="tab-stars" hidden><p class="play-note">${icon('info')}<span>${escapeHtml(t('gameplay.galaxy.stars_text'))}</span></p>
          <div class="inline-form">
            <label>${escapeHtml(t('gameplay.galaxy.system'))}<select id="star-system" required></select></label>
            <div><button type="button" id="star-choice">${escapeHtml(t('gameplay.galaxy.go'))}</button></div>
          </div>
          <div class="map-frame"><canvas id="galaxy-map" aria-hidden="true"></canvas></div></div>
        <div id="panel-colonies" role="tabpanel" aria-labelledby="tab-colonies" hidden></div>
        <div id="panel-addresses" role="tabpanel" aria-labelledby="tab-addresses" hidden></div>
        <div id="panel-debris" role="tabpanel" aria-labelledby="tab-debris" hidden></div>`;
      const map = galaxyPage(root, { planet, planets, moons, galaxies, rules, userId: me.id, universeId: me.universeId, policy: me.galaxyShape, here: { ...here } });
      root._map = map;
      whenLeft(root, () => map.stop());
      await map.open();
      if (root.isConnected && root._map === map) map.watch();
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

  const GALAXY_FORMS = ['spiral', 'barred', 'elliptical', 'ring', 'irregular', 'lenticular', 'flocculent', 'interacting', 'polar'];
  // Ann et al. (2015), table 2, doi:10.1088/0067-0049/217/2/27.
  // Keep the 5,836-object sample totals. Dwarf ellipticals share the elliptical
  // renderer. Reserve rare visual subtypes within spiral and irregular families.
  const GALAXY_WEIGHTS = {
    elliptical: 85 + 1093, lenticular: 286,
    spiral: 489, barred: 1162, flocculent: 210, ring: 12, polar: 1,
    irregular: 2440, interacting: 58
  };
  const GALAXY_TOTAL = Object.values(GALAXY_WEIGHTS).reduce((a, b) => a + b, 0);

  function galaxyForm(galaxy, universeId = 1, policy = 'flocculent') {
    if (policy !== 'observed') return GALAXY_FORMS.includes(policy) ? policy : 'flocculent';
    // Stable across sessions, players, language changes and new system discovery.
    let hash = 2166136261;
    for (const char of String(universeId) + '/' + galaxy) {
      hash = Math.imul(hash ^ char.charCodeAt(0), 16777619);
    }
    hash = Math.imul(hash ^ (hash >>> 16), 0x7feb352d);
    hash = Math.imul(hash ^ (hash >>> 15), 0x846ca68b);
    let draw = ((hash ^ (hash >>> 16)) >>> 0) / 2 ** 32 * GALAXY_TOTAL;
    for (const form of GALAXY_FORMS) {
      draw -= GALAXY_WEIGHTS[form];
      if (draw < 0) return form;
    }
  }


  function galaxyPage(root, { planet, planets, moons, galaxies, rules, userId, universeId, policy, here }) {
    const addresses = userId && universeId && galaxyAddresses($('#panel-addresses', root), userId, universeId, at => {
      Object.assign(here, at);
      $('#tab-system', root).click();
      go();
    });
    let relocation;
    let tags;
    const stopProfile = galaxyProfile(root);
    const form = $('#galaxy-controls', root);
    const { galaxy: galaxyField, system: systemField } = form.elements;
    const systemMap = systemCanvas($('#system-map', root), (position) => choose(position, true));
    const starMap = starCanvas($('#galaxy-map', root), planets, (system) => { here.system = system; here.position = 0; open(); });
    function drawGalaxy() {
      const about = galaxies.find((item) => item.galaxy === here.galaxy);
      const shape = galaxyForm(here.galaxy, universeId, policy);
      starMap.draw({ systems: most(), galaxy: here.galaxy, system: here.system, stars: about?.stars ?? '', shape });
    }
    const phalanxes = moons.filter((moon) => numeric(moon.buildings?.sensorPhalanx) > 0);
    let view = null;
    let tab = 'system';
    let round = 0;

    const most = () => galaxies.find((item) => item.galaxy === numeric(here.galaxy))?.systems ?? 1;
    const emptySlot = (position) => ({ position, status: 'empty', planetName: null, occupant: null, moon: null, debrisMetal: 0, debrisCrystal: 0, debrisDeuterium: 0 });
    const slotAt = (position) => view.slots.find((slot) => slot.position === position) || emptySlot(position);

    const actionsOf = (slot) => {
      const at = { galaxy: view.galaxy, system: view.system, position: slot.position };
      const actions = placeActions(slot, at, rules.acsDefendEnabled && (slot.isOwn || tags?.includes(slot.allianceTag)));
      const scanner = phalanxes.find((moon) => moon.galaxy === at.galaxy && Math.abs(moon.system - at.system) < numeric(moon.buildings.sensorPhalanx) ** 2);
      if (scanner && slot.planetName && !slot.isOwn) actions.push({ symbol: 'phalanx', label: t('gameplay.moons.phalanx'), path: `/moons?moon=${id(scanner.id)}&tab=phalanx&to=${placeKey(at)}` });
      return actions;
    };
    const actionLinks = (slot, wide) => {
      const at = `${view.galaxy}:${view.system}:${slot.position}`;
      return `<div class="slot-actions">${actionsOf(slot).map((action) => `<a class="${wide ? 'button secondary compact' : 'tool'}" href="${escapeHtml(action.path)}"${wide ? '' : `${tipText(action.label)} aria-label="${escapeHtml(t('gameplay.galaxy.action_at', { action: action.label, place: `[${at}]` }))}"`}>${icon(action.symbol)}${wide ? `<span>${escapeHtml(action.label)}</span>` : ''}</a>`).join('')}</div>`;
    };
    const debrisOf = (slot) => ({ metal: slot.debrisMetal, crystal: slot.debrisCrystal, deuterium: slot.debrisDeuterium });

    // Give each dot a native, keyboard-selectable text equivalent. Avoid
    // building hundreds of options until the galaxy tab is actually used.
    function drawStars() {
      if (!view || tab !== 'stars') return;
      const select = $('#star-system', root);
      if (select.dataset.galaxy !== String(view.galaxy)) {
        const galaxy = galaxies.find(item => item.galaxy === view.galaxy);
        const names = new Map();
        for (const planet of planets) {
          if (planet.galaxy !== view.galaxy) continue;
          const group = names.get(planet.system) || [];
          group.push(planet.name);
          names.set(planet.system, group);
        }
        select.innerHTML = Array.from({ length: galaxy?.systems ?? 1 }, (_, index) => {
          const system = index + 1;
          const letter = galaxy?.stars?.[index];
          const star = letter && STAR_TONES[letter] ? t(`gameplay.galaxy.star_${letter.toLowerCase()}`) : '';
          const own = names.get(system);
          const label = [`[${view.galaxy}:${system}]`, star, own && t('gameplay.galaxy.yours'), ...(own || [])].filter(Boolean).join(' \u00b7 ');
          return `<option value="${system}">${escapeHtml(label)}</option>`;
        }).join('');
        select.dataset.galaxy = String(view.galaxy);
      }
      select.value = String(view.system);
    }

    function drawList() {
      const rows = Array.from({ length: view.positions }, (_, index) => slotAt(index + 1));
      const at = `[${view.galaxy}:${view.system}]`;
      const outside = `${view.galaxy}:${view.system}:${view.positions + 1}`;
      $('#system-list', root).innerHTML = `${dataTable({
        caption: t('gameplay.galaxy.list_caption', { place: at }), rows, empty: '', isOwn: (slot) => slot.isOwn, columns: [
          { label: t('gameplay.galaxy.position'), html: (slot) => `<button type="button" class="link-button" data-slot="${slot.position}" aria-label="${escapeHtml(t('gameplay.galaxy.show_position', { position: slot.position }))}">${slot.position}</button>` },
          { label: t('gameplay.kind.planet'), html: (slot) => (slot.planetName ? `<span class="slot-planet"${worldTip(slot)}>${globe(slot)}<span dir="auto">${escapeHtml(slot.planetName)}</span>${slot.moon ? `<span class="slot-moon"${tipText(slot.moon.name)}>${icon('moons')}<span class="sr-only">${escapeHtml(t('gameplay.galaxy.has_moon', { name: slot.moon.name }))}</span></span>` : ''}</span>` : `<span class="idle">${escapeHtml(t('gameplay.galaxy.free'))}</span>`) },
          { label: t('gameplay.galaxy.player'), html: galaxyPlayer },
          { label: t('gameplay.kind.debris'), html: (slot) => (sum(debrisOf(slot)) ? costList(debrisOf(slot)) : '') },
          { label: t('gameplay.galaxy.actions'), html: (slot) => actionLinks(slot, false) }
        ]
      })}<p class="play-note">${icon('m-expedition')}<span>${escapeHtml(t('gameplay.galaxy.expedition', { position: view.positions + 1 }))} <a href="/fleet?mission=expedition&to=${outside}">${escapeHtml(t('gameplay.galaxy.send_expedition'))}</a></span></p>`;
      $$('[data-slot]', root).forEach((button) => button.addEventListener('click', () => choose(Number(button.dataset.slot), true)));
    }

    /** The chosen position in full, under the map. */
    function choose(position, focus) {
      here.position = position;
      systemMap.select(position);
      const target = $('#slot-choice', root);
      if (!position) { target.innerHTML = ''; return; }
      const slot = slotAt(position);
      const at = { galaxy: view.galaxy, system: view.system, position };
      target.innerHTML = `<section class="panel slot-card" tabindex="-1" aria-label="${escapeHtml(place(at))}">${globe(slot)}<div><h2 dir="auto">${escapeHtml(slot.planetName || t('gameplay.galaxy.free'))} <small>${place(at)}</small></h2>${galaxyPlayer(slot)}${slot.moon ? `<p>${icon('moons')} ${escapeHtml(t('gameplay.galaxy.moon', { name: slot.moon.name, diameter: numeric(slot.moon.diameter) }))}</p>` : ''}<p class="idle">${worldName(slot) ? `${tipWord(escapeHtml(worldName(slot)), tipCard(worldCard(slot)))} · ` : ''}${escapeHtml(t('gameplay.galaxy.orbit', { distance: numeric(view.star.orbits[position - 1]) }))}</p>${sum(debrisOf(slot)) ? costList(debrisOf(slot)) : ''}</div>${actionLinks(slot, true)}${slot.playerId && !slot.isOwn ? reportFlag(t('social.report.world'), 'data-world-report') : ''}</section>`;
      if (addresses) {
        const save = document.createElement('button');
        save.type = 'button';
        save.className = 'secondary compact-button';
        save.textContent = t('gameplay.galaxy.save_address');
        save.addEventListener('click', () => addresses.edit({
          at: placeKey(at), seen: serverNow(), name: slot.planetName, world: worldName(slot),
          player: slot.occupant, tag: slot.allianceTag, moon: slot.moon?.name, debris: debrisOf(slot)
        }));
        $('.slot-card', target).append(save);
      }
      if (planet && !slot.planetName && !slot.occupant && !slot.moon && !slot.playerId) {
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'secondary compact-button';
        button.textContent = t('gameplay.move.here', { name: planet.name });
        $('.slot-card', target).append(button);
        relocation ||= relocationAvailable(planet);
        wireRelocation(button, planet, at, relocation, () => root.isConnected && loadGalaxy(root));
      }
      $('[data-world-report]', target)?.addEventListener('click', () => openReport({
        title: t('social.report.world') + ' ' + place(at), address: '/api/player-reports',
        target: { kind: 'world_name', targetId: Number(slot.playerId), at: [at.galaxy, at.system, at.position] }
      }));
      if (focus) {
        const card = $('.slot-card', target);
        card.focus({ preventScroll: true });
        card.scrollIntoView({ block: 'nearest' });
      }
    }

    async function open() {
      const mine = ++round;
      here.galaxy = Math.min(galaxies.length, Math.max(1, Math.floor(numeric(here.galaxy)) || 1));
      here.system = Math.min(most(), Math.max(1, Math.floor(numeric(here.system)) || 1));
      galaxyField.value = here.galaxy;
      systemField.value = here.system;
      systemField.max = most();
      const next = await api(`/api/galaxy/${here.galaxy}/${here.system}`);
      if (rules.acsDefendEnabled && !tags && next.slots.some((slot) => !slot.isOwn && slot.allianceTag)) {
        tags = await defenceTags(rules).catch(() => []);
      }
      if (mine !== round || !root.isConnected) return;
      const moved = !view || view.system !== next.system || view.galaxy !== next.galaxy;
      view = next;
      root._place = here;
      window.history.replaceState(null, '', `/galaxy?at=${here.galaxy}:${here.system}:${here.position || 1}`);
      drawSystem(moved);
      drawGalaxy();
      drawStars();
      if (tab === 'debris') await drawDebris(null);
    }

    function drawSystem(moved) {
      const about = galaxies.find((item) => item.galaxy === here.galaxy);
      const occupied = view.slots.filter(slot => slot.planetName).length;
      const stat = (label, values) => `<div><span>${escapeHtml(label)}</span><strong>${values.map(value =>
        `<bdi>${escapeHtml(value)}</bdi>`).join('')}</strong></div>`;
      $('#galaxy-status', root).innerHTML = [
        stat(t('gameplay.galaxy.system') + ' ' + view.system, [t('gameplay.galaxy.planets', {count:occupied})]),
        stat(t('gameplay.galaxy.galaxy') + ' ' + view.galaxy, [
          t('gameplay.galaxy.planets', {count:numeric(about?.planets)}),
          t('gameplay.galaxy.players', {count:numeric(about?.players)})
        ]),
        stat(t(`gameplay.galaxy.star_${view.star.letter.toLowerCase()}`), [formatNumber(numeric(view.star.kelvin)) + ' K'])
      ].join('');
      systemMap.draw(view, moved);
      drawList();
      choose(here.position && here.position <= view.positions ? here.position : 0, false);
    }

    // Only the participants get private fleet events. Read the public system
    // while visible to cover other players' arrivals and departures as well.
    let wake = () => {}, stopWatching = () => {};
    async function refreshSystem() {
      const before = view, token = round;
      const current = () => root.isConnected && tab === 'system' && token === round && view === before
        && before?.galaxy === here.galaxy && before.system === here.system;
      if (!current()) return;
      const next = await api(`/api/galaxy/${here.galaxy}/${here.system}`, { fresh: true });
      if (!current() || JSON.stringify(before) === JSON.stringify(next)) return;
      const [counts, allies] = await Promise.all([
        api('/api/galaxy', { fresh: true }).catch(() => null),
        rules.acsDefendEnabled && next.slots.some(slot => !slot.isOwn && slot.allianceTag)
          ? defenceTags(rules).catch(() => tags) : tags
      ]);
      if (!current()) return;
      if (counts) galaxies = counts;
      tags = allies;
      view = next;
      drawSystem(false);
    }

    function watch() {
      let timer, urgent = false, busy = false, pending = false, stopped = false, delay = 5000;
      const visible = () => !stopped && root.isConnected && tab === 'system' && !document.hidden && navigator.onLine !== false;
      function schedule(ms) {
        window.clearTimeout(timer);
        urgent = ms === 200 && visible();
        if (visible()) timer = window.setTimeout(check, ms);
      }
      async function check() {
        urgent = false;
        if (!visible()) return;
        busy = true;
        try { await refreshSystem(); delay = 5000; }
        catch { delay = Math.min(60000, delay * 2); }
        finally {
          busy = false;
          schedule(pending ? 200 : delay);
          pending = false;
        }
      }
      wake = () => {
        if (busy) pending = true;
        else if (!urgent || !visible()) schedule(200);
      };
      const unsubscribe = realtime.on(event => {
        if (event.type === 'resync' || /^(planet|colony|moon|debris|fleet|battle|alliance|player|galaxy)\./.test(event.data?.eventType || '')) wake();
      });
      document.addEventListener('visibilitychange', wake);
      window.addEventListener('online', wake);
      stopWatching = () => {
        stopped = true;
        window.clearTimeout(timer);
        unsubscribe();
        document.removeEventListener('visibilitychange', wake);
        window.removeEventListener('online', wake);
      };
      schedule(delay);
    }
    const go = () => open().catch((error) => notify({ tone: 'danger', id: 'galaxy', text: error.message }));

    async function drawDebris(after) {
      const panel = $('#panel-debris', root);
      const limit = 25;
      const fields = await api(`/api/debris?galaxy=${here.galaxy}&limit=${limit}${after ? `&after=${after}` : ''}`);
      panel.innerHTML = `<section class="panel">${dataTable({
        caption: t('gameplay.galaxy.debris_caption', { galaxy: here.galaxy }), rows: fields, empty: t('gameplay.galaxy.no_debris'), columns: [
          { label: t('gameplay.galaxy.place'), html: galaxyLink },
          { label: t('gameplay.galaxy.contents'), html: (field) => costList(field) },
          { label: t('gameplay.galaxy.actions'), html: (field) => `<a class="button secondary compact" href="/fleet?mission=harvest&to=${placeKey(field)}">${icon('m-harvest')}<span>${escapeHtml(missionName('harvest'))}</span></a>` }
        ]
      })}<div class="button-row">${after ? `<button type="button" class="secondary compact-button" data-first>${escapeHtml(t('gameplay.first_page'))}</button>` : ''}${fields.length === limit ? `<button type="button" class="secondary compact-button" data-more>${escapeHtml(t('gameplay.next_page'))}</button>` : ''}</div></section>`;
      const again = (from) => () => drawDebris(from).catch((error) => notify({ tone: 'danger', id: 'galaxy', text: error.message }));
      $('[data-first]', panel)?.addEventListener('click', again(null));
      $('[data-more]', panel)?.addEventListener('click', again(placeKey(fields.at(-1))));
    }

    form.addEventListener('submit', (event) => {
      event.preventDefault();
      Object.assign(here, { galaxy: numeric(galaxyField.value), system: numeric(systemField.value), position: 0 });
      go();
    });
    const step = (by) => () => {
      here.position = 0;
      here.system = (numeric(here.system) - 1 + by + most()) % most() + 1;
      go();
    };
    $('#galaxy-prev', root).addEventListener('click', step(-1));
    $('#galaxy-next', root).addEventListener('click', step(1));
    $('#galaxy-own', root).addEventListener('change', (event) => {
      const at = parsePlace(event.target.value);
      if (at) { Object.assign(here, at); go(); }
    });
    $('#star-choice', root).addEventListener('click', async () => {
      const requested = Number($('#star-system', root).value);
      if (!requested) return;
      Object.assign(here, { system: requested, position: 0 });
      try { await open(); }
      catch (error) { notify({ tone: 'danger', id: 'galaxy', text: error.message }); return; }
      if (root.isConnected && tab === 'stars' && view?.system === requested && here.system === requested) {
        const systemTab = $('#tab-system', root);
        systemTab.focus();
        systemTab.click();
      }
    });
    const board = $('#panel-colonies', root);
    let revision = 0;
    async function drawColonies() {
      const current = ++revision;
      if (!board.firstElementChild) board.textContent = t('gameplay.loading');
      const result = await captureApi('/api/galaxy/colonies');
      if (current !== revision || !board.isConnected || tab !== 'colonies') return;
      if (!result.ok) {
        board.innerHTML = `<p class="notice warn" role="alert">${escapeHtml(result.error)}</p><button type="button" data-renew>${escapeHtml(t('shell.view.refresh'))}</button>`;
        return;
      }
      board.innerHTML = colonyBoard(planets, moons, galaxies, result.value);
      if (!result.value.orders.some(order => order.status !== 'waiting' && order.status !== 'paused' && order.ends * 1000 <= serverNow())) startCountdowns(board, soon(() => {
        if (board.isConnected && tab === 'colonies' && current === revision) drawColonies();
      }));
      else startCountdowns(board);
    }
    board.addEventListener('click', event => {
      if (event.target.closest('[data-renew]')) return drawColonies();
      const button = event.target.closest('[data-orbit]');
      if (!button) return;
      Object.assign(here, parsePlace(button.dataset.orbit));
      $('#tab-system', root).click();
      go();
    });
    wireTabs($('.tabs', root), (chosen) => {
      tab = chosen.dataset.tab;
      form.hidden = tab === 'colonies' || tab === 'addresses';
      if (tab === 'addresses') addresses.draw();
      if (tab === 'colonies') drawColonies();
      else window.clearInterval(board._countdown);
      if (tab === 'system') { systemMap.resize(); wake(); }
      if (tab === 'stars') { drawStars(); starMap.resize(); }
      if (tab === 'debris') drawDebris(null).catch((error) => notify({ tone: 'danger', id: 'galaxy', text: error.message }));
    });
    return { open, watch, refreshSystem, stop: () => { round++; stopProfile(); stopWatching(); systemMap.stop(); starMap.stop(); } };
  }

  function colonyBoard(planets, moons, galaxies, snapshot) {
    const heading = (kind) => t(`page.${kind}`);
    const orbit = (body) => `<button type="button" class="link-button" data-orbit="${escapeHtml(placeKey(body))}">${place(body)}</button>`;
    function queue(body, lunar, kind) {
      const rows = snapshot.orders.filter(order => order.kind === kind && String(lunar ? order.moon : order.planet) === String(body.id));
      const first = rows[0];
      const label = `<span>${icon(kind)}${escapeHtml(heading(kind))}</span>`;
      if (!first) return `<li>${label}<small>${escapeHtml(t('gameplay.idle'))}</small></li>`;
      const name = kind === 'research' ? techName : kind === 'shipyard' ? unitName : buildingName;
      const item = order => (order.demolition ? '↓ ' : '') + name(order.item) + (kind === 'shipyard'
        ? ' × ' + formatNumber(order.amount) : ' · ' + t('gameplay.level', { level: numeric(order.amount) }));
      const clock = first.status === 'paused' ? escapeHtml(t('gameplay.paused')) : first.status === 'waiting'
        ? escapeHtml(t('shell.queue.waiting')) : `<time data-ends="${numeric(first.ends) * 1000}"></time>`;
      return `<li>${label}<strong tabindex="0"${tipText(rows.map(item).join(' → '))}>${queuePortrait(first)}${escapeHtml(item(first))}${rows.length > 1 ? ' +' + (rows.length - 1) : ''}</strong>${clock}</li>`;
    }
    function site(body, lunar) {
      const title = lunar ? `<a href="/moons?moon=${id(body.id)}"><bdi>${escapeHtml(body.name)}</bdi></a>` : `<bdi>${escapeHtml(body.name)}</bdi>`;
      const specs = [!lunar && worldName(body), t('gameplay.kilometres', { amount: numeric(body.diameter) }),
        !lunar && t('gameplay.overview.temperature_range', { min: numeric(body.temperatureMin), max: numeric(body.temperatureMax) }),
        t('gameplay.moons.fields', { used: numeric(body.fieldsUsed), total: numeric(body.fieldsMax) })].filter(Boolean);
      return `<div class="colony-site"><div><div class="colony-caption">${lunar ? icon('moons') : globe(body)}${title}${orbit(body)}</div>
        <small>${escapeHtml(specs.join(' · '))}</small></div>
        <ul class="plain-list">${(lunar ? ['buildings','shipyard'] : ['buildings','research','shipyard']).map(kind => queue(body, lunar, kind)).join('')}</ul></div>`;
    }
    const sorted = [...planets].sort((a,b) => a.galaxy-b.galaxy || a.system-b.system || a.position-b.position);
    const systems = new Map();
    for (const body of sorted) {
      const key = body.galaxy + ':' + body.system;
      if (!systems.has(key)) systems.set(key, []);
      systems.get(key).push(body);
    }
    return `<div class="panel-heading"><h2>${escapeHtml(t('gameplay.galaxy.colonies'))}</h2><button type="button" class="secondary compact-button" data-renew>${escapeHtml(t('shell.view.refresh'))}</button></div>`
      + [...systems].map(([key, bodies]) => {
        const { galaxy, system } = bodies[0];
        const star = galaxies.find(g => g.galaxy === galaxy)?.stars?.[system - 1];
        const neighbors = snapshot.neighbors.filter(other => other.galaxy === galaxy && other.system === system);
        return `<section class="panel colony-system"><h3>${escapeHtml(key)} · ${star ? escapeHtml(star + ' · ' + t(`gameplay.galaxy.star_${star.toLowerCase()}`)) : '—'}</h3>
          ${bodies.map(body => {
            const moon = moons.find(m => String(m.planetId) === String(body.id));
            return site(body, false) + (moon ? site(moon, true) : '');
          }).join('')}
          <details${neighbors.length <= 4 ? ' open' : ''}><summary>${escapeHtml(t('gameplay.galaxy.neighbors'))} · ${neighbors.length}</summary>
          ${neighbors.map(other => `<div class="colony-neighbor">${orbit(other)}${galaxyPlayer(other)}<bdi>${escapeHtml(other.planetName)}</bdi>${other.moon ? icon('moons') + '<bdi>' + escapeHtml(other.moon) + '</bdi>' : ''}</div>`).join('')}</details></section>`;
      }).join('');
  }

  // --- Maps -------------------------------------------------------------------
  // Both are only a second way to see and reach what the form and the list show.

  const colour = (name) => getComputedStyle(document.documentElement).getPropertyValue(`--${name}`).trim();
  const mapFont = (weight, size) => `${weight} ${size}px ${getComputedStyle(document.body).fontFamily}`;
  /** Centred text with a dark edge, so that lines behind it do not disturb it. It stays on the map. */
  function label(context, text, middle, y) {
    const half = context.measureText(text).width / 2 + 6;
    const x = Math.max(half, Math.min(context.canvas.clientWidth - half, middle));
    context.strokeStyle = colour('deck');
    context.lineWidth = 4;
    context.lineJoin = 'round';
    context.strokeText(text, x, y);
    context.fillText(text, x, y);
  }

  /** A canvas as wide as its frame, sharp on every screen, with places to click. */
  function mapCanvas(canvas, heightFor, paint, onPick) {
    const context = canvas.getContext('2d');
    let spots = [];
    let hovered = null;
    let size = { width: 0, height: 0 };
    let frame = 0;
    const redraw = () => {
      window.cancelAnimationFrame(frame);
      frame = window.requestAnimationFrame(() => {
        if (!size.width) return;
        const scale = window.devicePixelRatio || 1;
        context.setTransform(scale, 0, 0, scale, 0, 0);
        context.clearRect(0, 0, size.width, size.height);
        spots = paint(context, size, hovered) || [];
      });
    };
    function resize() {
      const width = canvas.parentElement.clientWidth;
      if (!width) return;
      size = { width, height: heightFor(width) };
      const scale = window.devicePixelRatio || 1;
      canvas.width = Math.round(size.width * scale);
      canvas.height = Math.round(size.height * scale);
      canvas.style.height = `${size.height}px`;
      redraw();
    }
    const spotAt = (event) => {
      const box = canvas.getBoundingClientRect();
      const x = event.clientX - box.left;
      const y = event.clientY - box.top;
      return spots.map((spot) => ({ spot, far: Math.hypot(spot.x - x, spot.y - y) })).filter(({ spot, far }) => far <= spot.r).sort((a, b) => a.far - b.far)[0]?.spot ?? null;
    };
    canvas.addEventListener('pointermove', (event) => {
      const next = spotAt(event)?.value ?? null;
      canvas.style.cursor = next === null ? '' : 'pointer';
      if (next !== hovered) { hovered = next; redraw(); }
    });
    canvas.addEventListener('pointerleave', () => { hovered = null; redraw(); });
    canvas.addEventListener('click', (event) => { const spot = spotAt(event); if (spot) onPick(spot.value); });
    const watcher = new ResizeObserver(resize);
    watcher.observe(canvas.parentElement);
    return { redraw, resize, stop: () => { watcher.disconnect(); window.cancelAnimationFrame(frame); } };
  }

  /** Colours of a star by its letter: the face, the limb and the light about it. */
  const STAR_TONES = {
    M: ['#ffb37a', '#f0662f', '#a8300f'],
    K: ['#ffd9a0', '#ffa24a', '#c05a18'],
    G: ['#fff6d8', '#ffd766', '#d9962a'],
    F: ['#ffffff', '#fff1c4', '#cdb277'],
    A: ['#ffffff', '#d9e6ff', '#7f9fe0'],
    B: ['#ffffff', '#aecbff', '#4a78e6'],
    R: ['#ffc08a', '#ea4f27', '#8c1c10']
  };
  const starTones = (letter) => STAR_TONES[letter] || STAR_TONES.G;
  /** How large a star is drawn, 0 to 1: a giant is not a hundred times a dwarf on paper. */
  const starSize = (radius) => Math.max(0, Math.min(1, (Math.log10(Math.max(.2, numeric(radius))) + .6) / 2.05));

  function describeSun(button, view) {
    const { letter, kelvin, radius, orbits = [] } = view.star;
    const amount = n => numeric(n).toLocaleString(language, { maximumFractionDigits: 3 });
    const title = `[${view.galaxy}:${view.system}] · ${letter} · ${t(`gameplay.galaxy.star_${letter.toLowerCase()}`)}`;
    const rows = [
      [t('gameplay.overview.temperature'), amount(kelvin) + ' K'],
      [t('gameplay.galaxy.solar_radius'), amount(radius) + ' R☉'],
      [t('gameplay.galaxy.inhabited'), view.slots.filter(slot => slot.planetName).length + ' / ' + view.positions]
    ];
    if (orbits.length) rows.push([t('gameplay.galaxy.orbit_span'), amount(orbits[0]) + ' – ' + amount(orbits.at(-1)) + ' AU']);
    button.setAttribute('aria-label', title);
    button.dataset.tipCard = JSON.stringify({ icon: 'energy', title, rows });
  }

  // The star is clipped by the canvas edge. Keep its input area on the
  // visible segment and short of the innermost planet as the map rotates.
  function positionSun(button, along, disc, tall) {
    const depth = Math.max(40, disc - along * .05 + 4);
    const span = 2 * Math.sqrt(Math.max(0, disc ** 2 - (along * .05) ** 2));
    button.style.width = (tall ? span : depth) + 'px';
    button.style.height = (tall ? depth : span) + 'px';
    button.classList.toggle('is-tall', tall);
    button.hidden = false;
  }

  /** The planets of one system on their orbits, the sun at one side. */
  function systemCanvas(canvas, onPick) {
    const sunButton = canvas.nextElementSibling;
    let view = null;
    let stopClocks = [];
    function release() {
      stopClocks.forEach((stop) => stop());
      stopClocks = [];
    }
    let selected = 0;
    let begun = 0;
    const images = new Map();
    const picture = (path) => {
      const safe = safeAssetPath(path);
      if (!safe) return null;
      if (!images.has(safe)) {
        const image = new Image();
        image.onload = () => map.redraw();
        image.src = safe;
        images.set(safe, image);
      }
      const image = images.get(safe);
      return image.complete && image.naturalWidth ? image : null;
    };
    const isTall = (width) => width < 620;

    function paint(context, { width, height }, hovered) {
      if (!view) return [];
      const tall = isTall(width);
      const along = tall ? height : width;
      const across = tall ? width : height;
      // Drawn as if the sun were at the left; a tall map is turned.
      const point = (x, y) => (tall ? { x: y, y: x } : { x, y });
      const sun = { x: -along * .05, y: across / 2 };
      const first = along * .1;
      const gap = (along - first - along * .045) / view.positions;
      const opening = moves() ? Math.min(1, (performance.now() - begun) / 450) : 1;
      const ease = 1 - (1 - opening) ** 3;
      const spots = [];
      const line = colour('line-strong');
      const centre = point(sun.x, sun.y);
      const [face, limb, halo] = starTones(view.star.letter);
      // It lies half outside the map; the largest still ends before the first planet.
      const disc = along * (.068 + .042 * starSize(view.star.radius));
      positionSun(sunButton, along, disc, tall);
      const glow = context.createRadialGradient(centre.x, centre.y, disc * .9, centre.x, centre.y, along * .24);
      glow.addColorStop(0, limb);
      glow.addColorStop(.18, halo);
      glow.addColorStop(1, 'transparent');
      context.globalAlpha = .7;
      context.fillStyle = glow;
      context.fillRect(0, 0, width, height);
      context.globalAlpha = 1;
      const ball = context.createRadialGradient(centre.x, centre.y, 0, centre.x, centre.y, disc);
      ball.addColorStop(0, face);
      ball.addColorStop(.72, face);
      ball.addColorStop(1, limb);
      context.beginPath();
      context.arc(centre.x, centre.y, disc, 0, Math.PI * 2);
      context.fillStyle = ball;
      context.fill();
      context.textAlign = 'center';
      for (let position = 1; position <= view.positions; position += 1) {
        const slot = view.slots.find((item) => item.position === position);
        const radius = first - sun.x + gap * (position - .5);
        // Neighbours stand high and low in turn, so that names have room. Below, the name needs some of it.
        const swing = Math.min(.8, (across / 2 - 46) / radius) * ([.78, -.92, 0][position % 3] + .08 * Math.sin(position * 2.4)) * ease;
        const spot = point(sun.x + radius * Math.cos(swing), sun.y + radius * Math.sin(swing));
        const active = position === selected || position === hovered;
        context.beginPath();
        context.arc(centre.x, centre.y, radius, 0, Math.PI * 2);
        context.strokeStyle = active ? colour('sun') : line;
        context.globalAlpha = active ? .9 : .28;
        context.lineWidth = 1;
        context.stroke();
        context.globalAlpha = 1;
        const planet = slot?.planetName;
        const r = planet ? Math.min(19, gap * .36 + 5) : 4;
        if (slot && numeric(slot.debrisMetal) + numeric(slot.debrisCrystal) + numeric(slot.debrisDeuterium) > 0) {
          // As many pieces of each kind as its share, more of them for a richer field.
          const parts = [['metal', slot.debrisMetal], ['crystal', slot.debrisCrystal], ['deuterium', slot.debrisDeuterium]].map(([name, amount]) => [colour(name), numeric(amount)]);
          const total = parts.reduce((all, [, amount]) => all + amount, 0);
          const pieces = Math.max(8, Math.min(30, Math.round(Math.log10(total + 1) * 4.5)));
          for (let index = 0; index < pieces; index += 1) {
            let left = (index * .618034 % 1) * total;
            const [tone] = parts.find(([, amount]) => { left -= amount; return left < 0; }) || parts[0];
            const turn = index * 2.399;
            const far = r + 6 + (index % 5) * 2.2;
            const size = 1.4 + (index * 7 % 5) * .3;
            context.fillStyle = tone;
            context.fillRect(spot.x + Math.cos(turn) * far, spot.y + Math.sin(turn) * far, size, size);
          }
        }
        if (planet) {
          const image = picture(slot.iconUrl);
          context.save();
          context.beginPath();
          context.arc(spot.x, spot.y, r, 0, Math.PI * 2);
          context.clip();
          context.fillStyle = colour('hover');
          context.fillRect(spot.x - r, spot.y - r, r * 2, r * 2);
          if (daytime.look(slot) === 'night') context.filter = 'brightness(.68) contrast(1.09)';
          if (image) context.drawImage(image, spot.x - r, spot.y - r, r * 2, r * 2);
          context.restore();
          if (slot.moon) {
            const small = 5;
            const [x, y] = [spot.x + r + 4, spot.y - r * .7];
            const moon = picture(slot.moon.iconUrl);
            context.save();
            context.beginPath();
            context.arc(x, y, small, 0, Math.PI * 2);
            context.clip();
            context.fillStyle = colour('metal');
            context.fillRect(x - small, y - small, small * 2, small * 2);
            if (daytime.look(slot.moon) === 'night') context.filter = 'brightness(.68) contrast(1.09)';
            if (moon) context.drawImage(moon, x - small, y - small, small * 2, small * 2);
            context.restore();
          }
        } else {
          context.beginPath();
          context.arc(spot.x, spot.y, r, 0, Math.PI * 2);
          context.fillStyle = colour('deck');
          context.fill();
          context.strokeStyle = line;
          context.stroke();
        }
        if (slot?.isOwn || active) {
          context.beginPath();
          context.arc(spot.x, spot.y, r + 4, 0, Math.PI * 2);
          context.strokeStyle = colour('sun');
          context.lineWidth = slot?.isOwn ? 2 : 1.25;
          context.stroke();
        }
        context.font = mapFont(600, 11);
        context.fillStyle = colour('muted');
        label(context, active && worldName(slot) ? `${position} · ${worldName(slot)}` : String(position), spot.x, spot.y - r - 8);
        if (planet) {
          const room = tall ? 130 : Math.max(74, gap * 1.9);
          const fit = (text) => {
            let shown = text;
            while (shown.length > 2 && context.measureText(shown).width > room) shown = `${shown.slice(0, -2)}…`;
            return shown;
          };
          context.fillStyle = colour('text');
          label(context, fit(slot.planetName), spot.x, spot.y + r + 15);
          context.font = mapFont(500, 10.5);
          context.fillStyle = slot.isOwn ? colour('sun') : colour('ice');
          label(context, fit((slot.occupant || '').replace(BOT_MARK, ` · ${t('shell.bot')}`)), spot.x, spot.y + r + 28);
        }
        spots.push({ ...spot, r: Math.max(16, r + 8), value: position });
      }
      if (opening < 1) map.redraw();
      return spots;
    }
    const map = mapCanvas(canvas, (width) => (isTall(width) ? 760 : Math.max(300, Math.min(400, width * .36))), paint, onPick);
    return {
      ...map,
      draw(next, moved) {
        release();
        view = next;
        describeSun(sunButton, view);
        for (const body of next.slots.flatMap((slot) => [slot, slot.moon])) {
          if (body?.day) stopClocks.push(daytime.watch(body, map.redraw));
        }
        if (moved) begun = performance.now();
        map.resize();
      },
      stop() { release(); map.stop(); },
      select(position) { selected = position; map.redraw(); }
    };
  }

  /** Numbers from 0 to 1 that are the same for the same start, so a galaxy always looks the same. */
  function steadyChance(start) {
    let state = Math.imul(start, 0x9e3779b1) >>> 0 || 1;
    return () => {
      state ^= state << 13; state >>>= 0;
      state ^= state >>> 17;
      state ^= state << 5; state >>>= 0;
      return state / 2 ** 32;
    };
  }

  // Common projection for luminous dust and the selectable systems. Coordinates
  // on the map never feed the navigation, distance or travel calculators.
  function galaxyProjection(galaxy, shape) {
    const seed = steadyChance(galaxy * 31);
    const angle = seed() * .95 - .475;
    const c = Math.cos(angle), s = Math.sin(angle);
    const tau = Math.PI * 2;
    const arms = shape === 'flocculent' ? 7 : shape === 'barred' ? 2 : 2 + galaxy % 2;
    return (index, chance) => {
      const noise = () => chance() + chance() + chance() - 1.5;
      const r = Math.sqrt(chance());
      const a = chance() * tau;
      let x, y;
      if (shape === 'elliptical' || shape === 'lenticular') {
        const radius = shape === 'elliptical' ? r ** 1.65 : r;
        x = Math.cos(a) * radius;
        y = Math.sin(a) * radius * (shape === 'elliptical' ? .77 : .38);
        if (shape === 'lenticular' && index % 4 === 0) { x *= .4; y *= 1.05; }
      } else if (shape === 'ring' || shape === 'polar') {
        const radius = .8 + noise() * .145;
        if (index % (shape === 'ring' ? 9 : 2) === 0) {
          x = Math.cos(a) * r * (shape === 'ring' ? .2 : .24);
          y = Math.sin(a) * r * (shape === 'ring' ? .2 : .93);
        } else {
          x = Math.cos(a) * radius;
          y = Math.sin(a) * radius * (shape === 'ring' ? .91 : .48);
        }
      } else if (shape === 'irregular') {
        const group = index % 7;
        x = .5 * Math.cos(2.35 * group) + noise() * .33;
        y = .4 * Math.sin(4.1 * group) + noise() * .38 + x * .26;
      } else if (shape === 'interacting') {
        const side = index % 2 ? 1 : -1;
        const turn = r * 5 + Math.PI * (index % 4 < 2) + .36 * noise();
        x = side * (.4 + Math.cos(turn) * r * .52);
        y = side * (.16 + Math.sin(turn) * r * .59);
      } else if (shape === 'barred' && index % 3 === 0) {
        x = chance() * .86 - .43;
        y = noise() * .12;
      } else {
        const bar = shape === 'barred' ? .4 : 0;
        const radius = bar + r * (1 - bar);
        const turn = index % arms / arms * tau + (bar ? r * r * 3.9 : 2.45 * Math.log(.12 + r)) + noise() * .38;
        const scatter = shape === 'flocculent' ? .12 : .055;
        x = Math.cos(turn) * radius + noise() * scatter;
        y = Math.sin(turn) * radius + noise() * scatter;
      }
      const bound = Math.max(1, Math.hypot(x, y));
      return [(x * c - y * s) / bound, (x * s + y * c) / bound];
    };
  }

  function galaxySystems(galaxy, shape, count) {
    const project = galaxyProjection(galaxy, shape);
    const chance = steadyChance(galaxy + 100);
    const grid = new Map();
    const cell = .95 / Math.sqrt(count);
    const key = (x, y) => x * 100000 + y;
    return Array.from({ length: count }, (_, i) => {
      let best, clearance = -1;
      for (let attempt = 0; attempt < 8; attempt++) {
        const [x, y] = project(i, chance);
        const col = Math.floor(x / cell), row = Math.floor(y / cell);
        let nearest = cell * cell;
        for (let u = col - 1; u <= col + 1; u++) {
          for (let v = row - 1; v <= row + 1; v++) {
            for (const point of grid.get(key(u, v)) || []) {
              nearest = Math.min(nearest, (point.x - x) ** 2 + (point.y - y) ** 2);
            }
          }
        }
        if (nearest > clearance) { clearance = nearest; best = { x, y, cell: key(col, row) }; }
        if (nearest === cell * cell) break;
      }
      if (!grid.has(best.cell)) grid.set(best.cell, []);
      grid.get(best.cell).push(best);
      return best;
    });
  }


  /** The dust, clouds and far stars of a galaxy. Drawn once for a size: it takes a while. */
  function starDust(width, height, scale, galaxy, centre, reach, shape) {
    const layer = document.createElement('canvas');
    layer.width = Math.round(width * scale);
    layer.height = Math.round(height * scale);
    const context = layer.getContext('2d');
    context.scale(scale, scale);
    const chance = steadyChance(galaxy);
    const [warm, bright, cool, violet, pale] = ['sun', 'sun-bright', 'crystal', 'dark-matter', 'text'].map(colour);
    const cloud = (x, y, radius, tone, strength) => {
      const glow = context.createRadialGradient(x, y, 0, x, y, radius);
      glow.addColorStop(0, tone);
      glow.addColorStop(1, 'transparent');
      context.globalAlpha = strength;
      context.fillStyle = glow;
      context.fillRect(x - radius, y - radius, radius * 2, radius * 2);
    };
    const project = galaxyProjection(galaxy, shape);
    const along = index => {
      const [x, y] = project(index, chance);
      return [centre.x + x * reach.x, centre.y + y * reach.y, Math.hypot(x, y)];
    };
    context.globalCompositeOperation = 'lighter';
    for (let index = 0; index < 130; index += 1) {
      const [x, y, far] = along(index);
      cloud(x, y, reach.y * (.1 + chance() * .16), far < .35 || shape === 'elliptical' ? warm : chance() < .6 ? cool : violet, .035 + chance() * .05);
    }
    for (let index = 0; index < 2600; index += 1) {
      const stray = index % 5 === 0;
      const [x, y, far] = stray ? [chance() * width, chance() * height, 1] : along(index);
      context.globalAlpha = (stray ? .1 : .18) + chance() * .4;
      context.fillStyle = chance() < .5 ? pale : far < .45 ? bright : cool;
      const size = .5 + chance() ** 4 * 1.3;
      context.fillRect(x, y, size, size);
    }
    // The core, as flat as the disc.
    context.translate(centre.x, centre.y);
    context.scale(reach.x / reach.y, 1);
    if (shape === 'interacting') {
      const [x, y] = project(0, () => 0);
      for (const sign of [-1, 1]) cloud(x * reach.y * sign, y * reach.y * sign, reach.y * .28, bright, .68);
    } else if (shape !== 'irregular') {
      cloud(0, 0, reach.y * (shape === 'ring' ? .22 : .5), warm, .42);
      cloud(0, 0, reach.y * .17, bright, .75);
    }
    return layer;
  }

  /** Keep the system positions stable when highlighting or resizing. */
  function starCanvas(canvas, planets, onPick) {
    let state = null;
    let points = [];
    let dust = null;
    let drawnFor = '';
    function paint(context, { width, height }, hovered) {
      if (!state) return [];
      const centre = { x: width / 2, y: height / 2 };
      const reach = { x: width / 2 - 40, y: height / 2 - 24 };
      const spots = [];
      const scale = window.devicePixelRatio || 1;
      const wanted = [width, height, scale, state.galaxy, state.shape, colour('sun')].join();
      if (drawnFor !== wanted) {
        dust = starDust(width, height, scale, state.galaxy, centre, reach, state.shape);
        drawnFor = wanted;
      }
      context.drawImage(dust, 0, 0, width, height);
      const own = new Map();
      planets.filter((planet) => planet.galaxy === state.galaxy).reverse().forEach((planet) => own.set(planet.system, planet.name));
      const mark = (text, at) => {
        context.font = mapFont(600, 12);
        context.textAlign = 'center';
        context.fillStyle = colour('text');
        label(context, text, at.x, at.y - 12);
      };
      const labels = [];
      for (let system = 1; system <= state.systems; system += 1) {
        const point = points[system - 1];
        const at = { x: centre.x + point.x * reach.x, y: centre.y + point.y * reach.y };
        const current = system === state.system;
        const letter = state.stars[system - 1];
        const size = { M: 1.1, K: 1.3, G: 1.5, F: 1.7, A: 2, B: 2.5, R: 2.8 }[letter] ?? 1.5;
        const tone = starTones(letter)[1];
        context.globalAlpha = own.has(system) ? .28 : .16;
        context.fillStyle = own.has(system) ? colour('sun') : tone;
        context.beginPath();
        context.arc(at.x, at.y, own.has(system) ? 11 : size * 2.6, 0, Math.PI * 2);
        context.fill();
        context.globalAlpha = 1;
        context.beginPath();
        context.arc(at.x, at.y, own.has(system) ? 5 : size, 0, Math.PI * 2);
        context.fill();
        if (current || system === hovered) {
          context.beginPath();
          context.arc(at.x, at.y, 9, 0, Math.PI * 2);
          context.strokeStyle = colour('sun-bright');
          context.lineWidth = 1.5;
          context.stroke();
        }
        if (system === hovered) labels.push([own.get(system) || `${state.galaxy}:${system}`, at]);
        else if (own.has(system)) labels.push([own.get(system), at]);
        else if (current) labels.push([`${state.galaxy}:${system}`, at]);
        spots.push({ ...at, r: 9, value: system });
      }
      // A name that would cover another one goes below its system.
      labels.forEach(([text, at], index) => {
        const covers = labels.slice(0, index).some(([, other]) => Math.abs(other.x - at.x) < 110 && Math.abs(other.y - at.y) < 16);
        mark(text, covers ? { x: at.x, y: at.y + 36 } : at);
      });
      return spots;
    }
    const map = mapCanvas(canvas, (width) => Math.max(320, Math.min(560, width * .55)), paint, onPick);
    return { ...map, draw(next) {
      if (state?.galaxy !== next.galaxy || state.shape !== next.shape || state.systems !== next.systems) {
        points = galaxySystems(next.galaxy, next.shape, next.systems);
      }
      state = next;
      map.resize();
      map.redraw();
    } };
  }
