
  // --- Overview -------------------------------------------------------------

  function seasonPanel(season) {
    if (!season) return '';
    const needsPass = season.access === 'pass';
    const label = season.ended ? t('shell.ended') : !season.price ? t('shell.free')
      : needsPass ? t('shell.pass', { amount: formatNumber(season.price) }) : t('shell.active');
    const awards = (season.rewards || []).map(step => `<li><strong>≤ #${numeric(step.toRank)}</strong>
      ${step.darkMatter ? darkMatter(step.darkMatter) : ''}
      ${step.cosmetic ? shopLine(shopArt(step.cosmetic, 'cosmetic'), escapeHtml(cosmeticName({code: step.cosmetic}))) : ''}</li>`).join('');
    return `<section class="panel season-panel"><div class="panel-heading"><h2>${escapeHtml(t('shell.season'))} · ${escapeHtml(season.name)}</h2>
      <a href="/achievements?tab=seasons">${escapeHtml(t('shell.standings'))}</a></div>
      <p>${escapeHtml(season.description)}</p><p class="button-row">${statusChip(t(`shell.boosts_${season.paidBoosts}`), 'info')}
      ${statusChip('×' + formatNumber(season.speed))} ${escapeHtml(formatDateTime(season.startsAtUnix*1000))} – ${escapeHtml(formatDateTime(season.endsAtUnix*1000))}</p>
      ${awards ? `<details><summary>${escapeHtml(t('shell.prizes'))}</summary><ul class="plain-list">${awards}</ul></details>` : ''}
      <p><strong>${escapeHtml(label)}</strong></p>
      ${needsPass ? `<p>${escapeHtml(t('shell.season_pass_terms'))}</p><div class="button-row">${darkMatter(season.balance)}
       <button type="button" data-season-pass${season.balance < season.price ? ' disabled' : ''}>${escapeHtml(t('shell.purchase'))}</button>
       <a href="/shop?tab=buy">${escapeHtml(t('commerce.tab.buy'))}</a></div>` : ''}</section>`;
  }

  function eventRequirement(condition) {
    const { mode, conditions, latch } = condition;
    if (conditions !== undefined) {
      if (!['all', 'any'].includes(mode) || !Array.isArray(conditions) || conditions.length < 2 || conditions.length > 8) return '';
      const items = conditions.map(eventConditionText);
      if (items.some(item => !item)) return '';
      const label = t(mode === 'all' ? 'social.events.require_all' : 'social.events.require_any');
      return `<div class="field-hint"><strong>${escapeHtml(label)}</strong>
        <ul>${items.map(item => `<li>${escapeHtml(item)}</li>`).join('')}</ul>
        ${latch ? escapeHtml(t('social.events.latch')) : ''}</div>`;
    }
    const leaf = eventConditionText(condition);
    if (!leaf) return '';
    const details = [t('social.events.condition'), leaf, latch && t('social.events.latch')].filter(Boolean);
    return `<p class="field-hint">${escapeHtml(details.join(' · '))}</p>`;
  }

  function eventConditionText(condition) {
    if (!condition || condition.conditions !== undefined) return '';
    const { metric, min, max, players } = condition;
    const labels = {
      population: 'social.events.population', total: 'social.events.total', economy: 'social.events.economy',
      research: 'social.events.research', military: 'social.events.military', utcHour: 'social.events.hour'
    };
    if (!Object.hasOwn(labels, metric)) return '';
    const value = n => metric === 'utcHour' ? String(n).padStart(2, '0') : formatNumber(n);
    const range = min == null ? '≤ ' + value(max) : max == null ? '≥ ' + value(min) : value(min) + ' – ' + value(max);
    const points = ['total', 'economy', 'research', 'military'].includes(metric);
    return t(labels[metric]) + ' ' + range + (points ? ' · ' + t('social.events.players') + ' ≥ ' + formatNumber(players ?? 1) : '');
  }

  function eventOverview(events, now, readOnly) {
    return events.map(event => {
      const starts = event.startsAt * 1000, ends = event.endsAt === null ? Infinity : event.endsAt * 1000;
      if (!(starts < ends && now < ends)) return '';
      const active = now >= starts;
      if (active && event.condition && !event.conditionMet) return '';
      const limit = active ? ends : starts;
      const label = active ? t('social.events.ends') : t('social.events.starts');
      const claim = t('social.check_in.claim');
      const action = event.claimed ? statusChip(t('social.events.claimed'), 'good')
        : active && !readOnly ? `<button type="button" class="compact-button" data-claim-event="${escapeHtml(event.id)}" aria-label="${escapeHtml(claim + ' · ' + event.title)}">${escapeHtml(claim)}</button>` : '';
      return `<article class="player-event">
        <div class="panel-heading"><h3 dir="auto">${escapeHtml(event.title)}</h3>
          ${statusChip(active ? t('social.events.active') : t('social.events.upcoming'), active ? 'good' : 'info')}</div>
        <p dir="auto">${escapeHtml(event.message)}</p>
        ${event.condition ? eventRequirement(event.condition) : ''}
        ${event.ruleChanges ? registrationRules(event) : ''}
        <div class="event-schedule"><span>${momentOf(event.startsAt)} – ${event.endsAt === null ? escapeHtml(t('social.events.no_end')) : momentOf(event.endsAt)}</span>
          ${Number.isFinite(limit) ? `<strong>${escapeHtml(label)} <span data-event-until="${limit}">${escapeHtml(formatDuration(Math.ceil((limit - now) / 1000)))}</span></strong>` : ''}</div>
        ${event.rewardDm > 0 ? `<div class="button-row">${darkMatter(event.rewardDm)}${action}</div>` : ''}
      </article>`;
    }).join('');
  }

  function watchPlayerEvents(root) {
    const target = $('[data-player-events]', root);
    const list = $('[data-event-list]', target);
    const path = '/api/achievements/events';
    const readOnly = Boolean(meta('staff-view'));
    let events = [], revision = 0, timer, stopped = false, rendered, claiming = false;
    const live = () => !stopped && target.isConnected;
    const stop = root._stopEvents = () => {
      stopped = true;
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', refresh);
    };
    function draw() {
      const now = serverNow();
      events = events.filter(event => event.endsAt === null || event.endsAt * 1000 > now);
      const signature = JSON.stringify(events.map(event => [event, event.startsAt * 1000 <= now]));
      if (signature !== rendered) {
        const focused = list.contains(document.activeElement);
        const wanted = focused && document.activeElement.dataset.claimEvent;
        list.innerHTML = eventOverview(events, now, readOnly);
        target.hidden = !list.innerHTML;
        if (focused && !target.hidden) {
          ($$('[data-claim-event]', list).find(button => button.dataset.claimEvent === wanted) || target).focus({ preventScroll: true });
        }
        rendered = signature;
      }
    }

    // Poll only this optional panel. A new phase gets an immediate fresh read
    // even if the previous poll failed or the tab slept through the boundary.
    let pollAt = 0;
    function tick() {
      clearTimeout(timer);
      if (!live()) return stop();
      if (document.hidden) return;
      const now = serverNow();
      let delay = pollAt - now;
      for (const node of $$('[data-event-until]', list)) {
        const left = Number(node.dataset.eventUntil) - now;
        if (left <= 0) { draw(); return refresh(); }
        node.textContent = formatDuration(Math.ceil(left / 1000));
        delay = Math.min(delay, 1000, left);
      }
      if (delay <= 0) return refresh();
      timer = setTimeout(tick, delay);
    }
    async function refresh() {
      clearTimeout(timer);
      if (!live()) return stop();
      if (document.hidden || claiming) return;
      const turn = ++revision;
      draw();
      pollAt = serverNow() + 45000;
      tick();
      const answer = await captureApi(path, { fresh: true });
      if (!live() || turn !== revision || !answer.ok) return;
      events = answer.value.events;
      draw();
      tick();
    }

    list.addEventListener('click', event => {
      const button = event.target.closest('[data-claim-event]');
      if (!button || claiming || readOnly || !live()) return;
      const item = events.find(row => String(row.id) === button.dataset.claimEvent);
      if (!item || item.claimed || (item.condition && !item.conditionMet) || item.rewardDm <= 0 || serverNow() < item.startsAt * 1000 || (item.endsAt !== null && serverNow() >= item.endsAt * 1000)) return refresh();
      withButtonLock(button, async () => {
        claiming = true;
        revision++;
        try {
          const answer = await send(path + '/' + id(item.id) + '/claim', {});
          if (!live()) return;
          item.claimed = answer.claimed;
          draw();
          shell.refresh();
          notify({ tone: 'good', text: answer.credited
            ? t('social.events.received', { amount: formatNumber(answer.rewardDm) })
            : t('social.events.claimed') });
        } catch (error) {
          if (!live()) return;
          if (error.status === 409) {
            events = events.filter(row => row !== item);
            draw();
            notify({ tone: 'danger', text: t('social.events.inactive') });
          } else tellRefusal(error);
        } finally {
          claiming = false;
          if (live()) refresh();
        }
      });
    });
    document.addEventListener('visibilitychange', refresh);
    whenLeft(root, stop);
    refresh();
  }

  // A read only reveals the action. Recheck policy and price every time the
  // dialog opens, then bind the write to exactly the source and price shown.
  async function relocationAvailable(planet) {
    if (meta('staff-view')) return false;
    const result = await captureApi(`/api/planets/${id(planet.id)}/relocate`, { fresh: true });
    return result.ok && result.value?.enabled === true;
  }

  function wireRelocation(button, planet, destination, available, reload, listeners) {
    if (!button) return;
    button.hidden = true;
    available.then(enabled => {
      if (!button.isConnected || listeners?.signal.aborted || !enabled) return;
      button.hidden = false;
      button.addEventListener('click', () => withButtonLock(button, async () => {
        try {
          const quote = await api(`/api/planets/${id(planet.id)}/relocate`, { fresh: true });
          if (!button.isConnected || listeners?.signal.aborted || meta('staff-view')) return;
          if (!quote.enabled) { button.hidden = true; return; }
          openRelocation(planet, quote, destination, reload);
        } catch (error) {
          notify({ tone: 'danger', id: 'relocation', text: relocationError(error) });
        }
      }), listeners);
    });
  }

  function relocationError(error) {
    const code = error?.code || error?.answer?.error || error;
    return texts[`gameplay.move.${code}`] || error?.message || t('gameplay.move.relocation_changed');
  }

  function relocationOrder(quote, target) {
    const { galaxy, system, position } = target;
    if (!quote.enabled || !quote.eligible || !Number.isSafeInteger(quote.cost) || quote.cost < 0 ||
        ![galaxy, system, position].every(value => Number.isSafeInteger(value) && value >= 1) ||
        galaxy > quote.maxGalaxy || system > quote.maxSystem || position > quote.maxPosition ||
        (galaxy === quote.galaxy && system === quote.system && position === quote.position)) return null;
    return { galaxy, system, position, cost: quote.cost, fromGalaxy: quote.galaxy, fromSystem: quote.system, fromPosition: quote.position };
  }

  function openRelocation(planet, quote, target, reload) {
    if (!quote.enabled || meta('staff-view')) return;
    const dialog = document.createElement('dialog');
    dialog.setAttribute('aria-labelledby', 'move-title');
    const dm = amount => `${formatNumber(amount)} ${t('shell.resource.dark_matter')}`;
    const cost = dm(quote.cost);
    const origin = place(quote);
    const moveTerms = [
      t('gameplay.move.price', { cost, balance: dm(quote.balance) }),
      quote.hours && quote.expiresAtUnix ? t('gameplay.move.window', { duration: formatDuration(quote.hours * 3600), time: shortMoment(quote.expiresAtUnix) }) : t('gameplay.move.anytime'),
      quote.limit ? t('gameplay.move.limit', { left: formatNumber(quote.remaining), total: formatNumber(quote.limit) }) : t('gameplay.move.unlimited'),
      t('gameplay.move.wait', { duration: formatDuration(quote.cooldownHours * 3600) }),
      quote.readyAtUnix && quote.reason === 'relocation_cooldown' ? t('gameplay.move.ready', { time: shortMoment(quote.readyAtUnix) }) : ''
    ];
    const field = (name, label, max) => `<label class="field">${escapeHtml(label)}<input name="${name}" type="number" inputmode="numeric" min="1" max="${numeric(max)}" required step="1" value="${target ? numeric(target[name]) : name === 'position' ? '' : numeric(quote[name])}"></label>`;
    dialog.innerHTML = `<h2 id="move-title">${escapeHtml(t('gameplay.move.title'))}</h2><p><strong dir="auto">${escapeHtml(planet.name)}</strong> ${origin}</p>
      <ul class="fact-list">${moveTerms.filter(Boolean).map(fact => `<li>${escapeHtml(fact)}</li>`).join('')}</ul>
      ${quote.eligible ? `<form method="post"><div class="toolbar">
        ${field('galaxy', t('gameplay.galaxy.galaxy'), quote.maxGalaxy)}
        ${field('system', t('gameplay.galaxy.system'), quote.maxSystem)}
        ${field('position', t('gameplay.galaxy.position'), quote.maxPosition)}
      </div><p class="form-feedback" role="status"></p><div class="dialog-actions">
        <button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button>
        <button type="submit">${escapeHtml(t('gameplay.move.review'))}</button></div></form>`
      : `<p class="callout">${escapeHtml(relocationError(quote.reason))}</p><div class="dialog-actions"><button type="button" data-close autofocus>${escapeHtml(t('shell.close'))}</button></div>`}`;
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    document.body.append(dialog);
    const form = $('form', dialog);
    const submit = $('[type="submit"]', dialog);
    form?.addEventListener('submit', event => {
      event.preventDefault();
      withButtonLock(submit, async () => {
        const order = relocationOrder(quote, { galaxy: form.elements.galaxy.valueAsNumber, system: form.elements.system.valueAsNumber, position: form.elements.position.valueAsNumber });
        if (!order) return feedback(form, t('gameplay.move.relocation_position'), true);
        const confirm = await confirmAction({
          title: t('gameplay.move.title'),
          text: t('gameplay.move.confirm', { name: planet.name, from: origin, to: place(order), cost }),
          confirm: t('gameplay.move.submit', { cost }), danger: quote.cost > 0
        });
        if (!confirm || !dialog.open || signedOut || meta('staff-view')) return;
        let result;
        try {
          result = await sendOnce(`/api/planets/${id(planet.id)}/relocate`, order);
        } catch (error) {
          const text = relocationError(error);
          if (dialog.open) feedback(form, text, true);
          else notify({ tone: 'danger', id: 'relocation', text });
          return;
        }
        dialog.close();
        notify({ tone: 'good', id: 'relocation', text: t('gameplay.move.done', { name: planet.name, place: place(result) }) });
        shell.refresh();
        await reload();
      });
    });
    openDialog(dialog);
  }

  function refreshOverview(root) {
    if (root.isConnected && root._overview) return loadOverview(root, true);
  }

  function specializationPanel(info) {
    if (!info?.playerEnabled && !info?.allianceEnabled) return '';
    const group = (scope, choices, mayChoose) => {
      if (!(scope === 'player' ? info.playerEnabled : info.allianceEnabled)) return '';
      const selected = info[scope];
      const active = selected ? [selected] : choices;
      return `<section class="panel"><div class="panel-heading"><h2>${escapeHtml(t('gameplay.classes.' + scope))}</h2></div>
        ${!mayChoose && !selected ? `<p>${escapeHtml(t('gameplay.classes.founder'))}</p>` : ''}
        <div class="class-choices">${active.map(key => `<div>
          <strong>${escapeHtml(t('gameplay.classes.' + key))}</strong>
          <p>${escapeHtml(t('gameplay.classes.' + key + '_hint'))}</p>
          ${!selected && mayChoose ? `<button type="button" class="secondary compact-button" data-specialize="${key}">${escapeHtml(t('gameplay.classes.choose'))}</button>` : ''}
        </div>`).join('')}</div></section>`;
    };
    return group('player', ['collector','general','discoverer'], true)
      + group('alliance', ['trader','warrior','researcher'], info.founder);
  }

  async function loadOverview(root, updating = false) {
    const request = root._overviewRequest = {};
    const current = () => root.isConnected && root._overviewRequest === request;
    const reload = () => refreshOverview(root);
    if (!updating) loading(root, t('gameplay.loading'));
    try {
      const { planet, planets } = await chosenPlanet(root);
      if (!current()) return;
      const at = `/api/planets/${id(planet.id)}`;
      const [projection, builds, research, units, fleets, moons, dock, vacation, attacks, rules, entry, classes] = await Promise.all([
        planet.resources ?? api(`${at}/resources`), api(`${at}/build-queue`), api('/api/research/queue'), api(`/api/shipyard/${id(planet.id)}/queue`),
        api('/api/fleet'), api('/api/moons'), api(`${at}/space-dock`), api('/api/account/vacation'), incomingAttacks(), jointRules(), captureApi('/api/season-pass'), captureApi('/api/marketplace/classes')
      ]);
      if (!current() || String(planet.id) !== String(root.dataset.selectedPlanet)) return;
      const moon = moons.find((item) => String(item.planetId) === String(planet.id));
      const under = fleets.filter(isFlying).sort((a, b) => a.phaseDueAt - b.phaseDueAt);
      const saved = presentUnits(dock.ships);
      const delay = vacationDelay(vacation);
      const season = entry.ok ? entry.value : null;
      const html = `
        ${seasonPanel(season)}
        ${planetHero(planet, moon)}
        ${energyStrip(shortageOf(projection), waysLink())}
        ${specializationPanel(classes?.ok && classes.value)}
        ${vacation.active ? `<p class="callout">${escapeHtml(t('gameplay.vacation.on'))} <a href="/vacation">${escapeHtml(t('gameplay.vacation.open'))}</a></p>` : ''}
        ${delay ? `<p class="callout plan-hint is-error" role="status">${icon('warning')}<span>${escapeHtml(delay)} <a href="/vacation">${escapeHtml(t('gameplay.vacation.open'))}</a></span></p>` : ''}
        <div class="play-columns">
          <div class="play-main">
            ${incomingPanel(attacks)}
            <div data-check-in data-daily-shortcut tabindex="-1" hidden></div>
            <div class="browser-suggestion" data-daily-shortcut hidden></div>
            <section class="panel" data-player-events hidden tabindex="-1"><h2>${escapeHtml(t('social.events.title'))}</h2><div data-event-list></div></section>
            <section class="panel"><div class="panel-heading"><h2>${escapeHtml(t('gameplay.overview.fleets'))}</h2><a href="/fleet">${escapeHtml(t('gameplay.overview.send_fleet'))}</a></div>${under.length ? movementList(under.slice(0, 6), rules) : emptyState(t('gameplay.overview.no_fleets'))}</section>
            <section class="panel"><h2>${escapeHtml(t('gameplay.overview.work'))}</h2>${workList(builds, research, units)}</section>
            ${saved.length ? `<section class="panel" id="space-dock"><div class="panel-heading"><h2>${escapeHtml(t('gameplay.dock.title'))}</h2><button type="button" id="claim-dock">${escapeHtml(t('gameplay.dock.claim'))}</button></div><p>${escapeHtml(t('gameplay.dock.text', { time: formatDuration(dock.expiresInSeconds) }))}</p>${unitTiles(dock.ships, '')}</section>` : ''}
            <section class="panel"><div class="panel-heading"><h2>${escapeHtml(t('gameplay.overview.stationed'))}</h2><a href="/shipyard">${escapeHtml(t('page.shipyard'))}</a></div>${unitTiles({ ...planet.ships, ...planet.defences }, t('gameplay.overview.none_stationed'))}</section>
            ${coloniesTable(planets)}
          </div>
          <div class="play-side">
            ${productionPanel(projection, vacation.active, planet)}
            <section class="panel"><div class="panel-heading"><h2>${escapeHtml(t('gameplay.overview.colonies'))}</h2><span class="count-badge">${formatNumber(planets.length)}</span></div><ul class="colony-list">${planets.map((item) => `<li><button type="button" class="colony-choice" data-pick="${escapeHtml(item.id)}"${item === planet ? ' aria-current="true"' : ''}${worldTip(item)}>${globe(item)}<span class="colony-text"><strong dir="auto">${escapeHtml(item.name)}</strong><small>${place(item)}</small>${energyMark(item)}</span></button></li>`).join('')}</ul></section>
            <section class="panel"><h2>${escapeHtml(t('gameplay.overview.manage'))}</h2><form method="post" id="rename-planet-form" class="rename-form" novalidate><div class="field"><label for="planet-name">${escapeHtml(t('gameplay.rename.label'))}</label><input id="planet-name" name="name" value="${escapeHtml(planet.name)}" maxlength="100" required aria-describedby="planet-name-error"><p class="field-error" id="planet-name-error" hidden></p></div><button type="submit" class="secondary">${escapeHtml(t('gameplay.rename.submit'))}</button><p class="form-feedback" role="status"></p></form><hr><button type="button" class="secondary" id="relocate-open" hidden>${escapeHtml(t('gameplay.move.title'))}</button> <button type="button" class="danger" id="abandon-open">${escapeHtml(t('gameplay.abandon.open'))}</button></section>
          </div>
        </div>`;
      root._overview?.controller.abort();
      const controller = new AbortController();
      const listeners = { signal: controller.signal };
      if (root._overview?.planet === planet.id && $('[data-player-events]', root)) {
        patchFlightBoard(root, html);
      } else {
        root._stopEvents?.();
        root.innerHTML = html;
        watchPlayerEvents(root);
        showCheckIn(root);
        browserAlerts.invite($('.browser-suggestion', root));
      }
      root._overview = { planet: planet.id, controller };
      $$('[data-specialize]', root).forEach(button => button.addEventListener('click', () => withButtonLock(button, async () => {
        const choice = button.dataset.specialize;
        if (!await confirmAction({ title:t('gameplay.classes.' + choice), text:t('gameplay.classes.permanent'), confirm:t('gameplay.classes.choose') })) return;
        try {
          await send('/api/marketplace/classes', {choice});
          shell.refresh();
          await reload();
        } catch (error) { notify({tone:'danger',text:error.message}); }
      }), listeners));
      $('[data-season-pass]',root)?.addEventListener('click', event => withButtonLock(event.currentTarget, async () => {
        if (!await confirmAction({title: season.name, text: t('shell.pass', {amount: formatNumber(season.price)}) + ' · ' + t('shell.season_pass_terms'), confirm: t('shell.purchase')})) return;
        try {
          await send('/api/season-pass', { ladderId: season.id, price: season.price });
          notify({tone:'good',text:t('shell.active')});
          await reload();
        } catch (error) { notify({tone:'danger',text:error.message}); }
      }), listeners);
      homeworld.start(root, { at: planet, kind: 'planet', moon, fleets, attacks, builds, units });
      $$('[data-pick]', root).forEach((button) => button.addEventListener('click', () => colony.set(button.dataset.pick), listeners));
      const claim = $('#claim-dock', root);
      claim?.addEventListener('click', () => withButtonLock(claim, async () => {
        try {
          const answer = await send(`${at}/space-dock/claim`);
          notify({ tone: 'good', id: 'dock', text: t('gameplay.dock.claimed', { count: sum(answer.ships) }) });
          await reload();
        } catch (error) { notify({ tone: 'danger', id: 'dock', text: error.message }); }
      }), listeners);
      const adjust = $('#adjust-production', root);
      adjust?.addEventListener('click', () => withButtonLock(adjust, () => openProduction(planet, adjust)), listeners);
      const rename = $('#rename-planet-form', root);
      rename.addEventListener('submit', (event) => {
        event.preventDefault();
        if (!validateForm(rename)) return;
        withButtonLock($('[type="submit"]', rename), async () => {
          try {
            const answer = await send(`${at}/rename`, { name: rename.elements.name.value });
            notify({ tone: 'good', id: 'rename', text: t('gameplay.rename.done', { name: answer.newName }) });
            shell.refresh();
            await reload();
          } catch (error) { feedback(rename, error.message, true); }
        });
      }, listeners);
      wireRelocation($('#relocate-open', root), planet, null, relocationAvailable(planet), reload, listeners);
      const abandon = $('#abandon-open', root);
      abandon.addEventListener('click', () => withButtonLock(abandon, () => openAbandon(planet)), listeners);
      drawForecasts(root);
      startCountdowns(root, soon(reload));
      if (!updating) finish(root);
    } catch (error) {
      if (!current()) return;
      if (updating) notify({ tone: 'warn', id: 'overview-refresh', text: error.message });
      else failure(root, error, () => loadOverview(root));
    }
  }

  function planetHero(planet, moon) {
    const facts = [
      ...(worldName(planet) ? [['overview', t('gameplay.overview.type'), worldName(planet), worldCard(planet)]] : []),
      ['fields', t('gameplay.overview.fields'), t('gameplay.of', { amount: numeric(planet.fieldsUsed), total: numeric(planet.fieldsMax) }), { text: t('gameplay.buildings.fields_text'), rows: [[t('tooltips.free_fields'), formatNumber(Math.max(0, numeric(planet.fieldsMax) - numeric(planet.fieldsUsed)))]] }],
      ['temperature', t('gameplay.overview.temperature'), t('gameplay.overview.temperature_range', { min: numeric(planet.temperatureMin), max: numeric(planet.temperatureMax) }), { text: t('tooltips.temperature') }],
      ['planet', t('gameplay.overview.diameter'), t('gameplay.kilometres', { amount: numeric(planet.diameter) })]
    ];
    return `<section class="planet-hero" aria-labelledby="planet-title">${homeworld.html()}<div class="hero-overlay"><div><h2 id="planet-title" dir="auto">${escapeHtml(planet.name)}</h2><p>${galaxyLink(planet)}${moon ? ` <a class="hero-moon" href="/moons?moon=${id(moon.id)}">${icon('moons')}<span dir="auto">${escapeHtml(moon.name)}</span></a>` : ''}</p></div><dl class="hero-facts">${facts.map(([symbol, label, value, about]) => `<div>${icon(symbol)}<dt>${escapeHtml(label)}</dt><dd>${tipWord(escapeHtml(value) + (symbol === 'fields' ? fieldShare(planet) : ''), about && tipCard({ icon: symbol, title: label, ...about }))}</dd></div>`).join('')}</dl></div></section>`;
  }

  function workList(builds, research, units) {
    const rows = [
      ['/buildings', 'buildings', builds.filter(isRunning).map((order) => [buildingOrderTitle(order), order.finishesInSeconds, order])],
      ['/research', 'research', research.filter(isRunning).map((order) => [t('gameplay.to_level', { name: techName(order.techId), level: numeric(order.levelTarget) }), order.finishesInSeconds, order])],
      ['/shipyard', 'shipyard', units.filter(isRunning).map((order) => [t('gameplay.count_of', { amount: numeric(order.count), name: unitName(order.shipType) }), order.completesInSeconds, order])]
    ];
    const titles = { '/buildings': t('page.buildings'), '/research': t('page.research'), '/shipyard': t('page.shipyard') };
    return `<ul class="work-list">${rows.map(([path, symbol, [first]]) => `<li>${icon(symbol)}<a href="${path}">${escapeHtml(titles[path])}</a>${first ? `<span class="work-order">${queuePortrait(first[2])}<span>${escapeHtml(first[0])}</span></span><time class="queue-time" data-ends="${serverNow() + numeric(first[1]) * 1000}">${escapeHtml(formatDuration(first[1]))}</time>` : `<span class="idle">${escapeHtml(t('gameplay.idle'))}</span>`}</li>`).join('')}</ul>`;
  }

  /** Where production comes from. The amounts in stock are in the bar at the top. */
  function productionPanel(projection, vacation, planet) {
    const { productionPerHour: rate, productionBreakdown: parts, storageCap: cap, energy } = projection;
    const line = (name, amount) => `<tr class="resource-${name}"><th scope="row">${icon(name)}${thingLink(`r-${name}`, RESOURCE_LABELS[name]())}</th><td class="number">${escapeHtml(signed(amount))}</td><td class="number">${shortNumber(cap[name])}</td></tr>`;
    const notes = [];
    if (numeric(parts.fusionFuelPerHour) > 0) notes.push(t('gameplay.production.fusion', { amount: numeric(parts.fusionFuelPerHour) }));
    const paused = vacation || projection.onVacation;
    if (paused) notes.push(t('gameplay.production.vacation'));
    return `<section class="panel"><h2>${escapeHtml(t('gameplay.production.title'))}</h2><table class="production"><caption class="sr-only">${escapeHtml(t('gameplay.production.caption'))}</caption><thead><tr><th scope="col">${escapeHtml(t('gameplay.production.resource'))}</th><th scope="col" class="number">${icon('production')}${escapeHtml(t('gameplay.production.per_hour'))}</th><th scope="col" class="number">${icon('storage')}${escapeHtml(t('gameplay.production.storage'))}</th></tr></thead><tbody>${['metal', 'crystal', 'deuterium'].map((name) => line(name, rate[name])).join('')}</tbody></table><p class="energy-line resource-energy">${icon('energy')}<span>${escapeHtml(t('gameplay.production.energy', { demand: numeric(energy.demand), supply: numeric(energy.supply) }))}</span></p>${notes.map((note) => `<p class="field-hint">${escapeHtml(note)}</p>`).join('')}
      ${meta('staff-view') || !builtOutputs(planet).length ? '' : `<button type="button" class="secondary" id="adjust-production" aria-haspopup="dialog"${paused ? ' disabled' : ''}>${icon('production')}${escapeHtml(t('gameplay.production.adjust'))}</button>`}
      <h3>${escapeHtml(t('forecast.storage'))}</h3><div class="storage-lines">${STOCKS.map((name) => storageLine(projection.planetId, name)).join('')}</div><p class="field-hint">${escapeHtml(t('forecast.current_rate'))}</p></section>`;
  }

  // The server calculates the colony's actual income, demand and fusion fuel.
  // Read its percentages on opening so overview refreshes cannot reset edits.
  const OUTPUT_KEYS = ['metalMine', 'crystalMine', 'deuteriumSynthesizer', 'solarPlant', 'fusionReactor', 'solarSatellite'];
  const outputSteps = Array.from({ length: 11 }, (_, i) => 100 - i * 10);

  // Base income and saved percentages are not evidence of a built producer.
  function builtOutputs(planet) {
    return OUTPUT_KEYS.filter(key => {
      const owned = key === 'solarSatellite' ? planet.ships : planet.buildings;
      return Number(owned?.[key] ?? owned?.[ruleKey(key)]) > 0;
    });
  }

  function productionForm(planet, settings, visible = builtOutputs(planet)) {
    const canBalance = visible.some(key => OUTPUT_KEYS.indexOf(key) < 3);
    const percent = new Intl.NumberFormat(language, { style: 'percent' });
    const row = (key) => {
      const satellite = key === 'solarSatellite';
      const name = satellite ? unitName(key) : buildingName(key);
      const symbol = (satellite ? 'u-' : 'b-') + ruleKey(key);
      const current = settings[key] ?? 100;
      const options = outputSteps.map((value) => `<option value="${value}"${value === current ? ' selected' : ''}>${escapeHtml(percent.format(value / 100))}</option>`).join('');
      return `<div class="output-row"><label for="output-${key}">${icon(symbol)}<span>${escapeHtml(name)}</span></label><select name="${key}" id="output-${key}">${options}</select></div>`;
    };
    return `<h2 id="output-title">${escapeHtml(t('gameplay.production.title'))} · <bdi>${escapeHtml(planet.name)}</bdi></h2>
      <p class="field-hint" id="output-help">${escapeHtml(t('gameplay.production.help'))}</p>
      <form method="post"><div class="output-grid"><fieldset aria-labelledby="output-title">${visible.map(row).join('')}
        <div class="output-presets"><button type="button" class="secondary compact-button" data-full>${escapeHtml(t('gameplay.production.full'))}</button>
        <button type="button" class="secondary compact-button" data-reset>${escapeHtml(t('gameplay.production.reset'))}</button></div></fieldset>
        <section class="output-preview"><h3>${escapeHtml(t('gameplay.production.preview'))}</h3>
          <div data-estimate></div>${canBalance ? `<button type="button" class="secondary" data-balance>${icon('adjust-output')}${escapeHtml(t('gameplay.production.auto_balance'))}</button>
          <p class="field-hint">${escapeHtml(t('gameplay.production.balance_hint'))}</p>` : ''}
          <p role="status" data-result></p></section></div>
      <p class="form-feedback" role="status"></p><div class="dialog-actions">
        <button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button>
        <button type="submit">${escapeHtml(t('gameplay.production.save'))}</button>
      </div></form>`;
  }

  function productionEstimate(current, planned) {
    const { supply, demand, net } = planned.energy;
    const rate = (preview, key) => preview ? escapeHtml(signed(Math.round(preview.productionPerHour[key]))) : '—';
    const rows = ['metal', 'crystal', 'deuterium'].map(key =>
      `<tr><th scope="row">${icon(key)}${escapeHtml(RESOURCE_LABELS[key]())}</th><td>${rate(current, key)}</td><td>${rate(planned, key)}</td></tr>`).join('');
    return `<table><thead><tr><th>${escapeHtml(t('gameplay.production.per_hour'))}</th><th>${escapeHtml(t('gameplay.production.current'))}</th><th>${escapeHtml(t('gameplay.production.proposed'))}</th></tr></thead><tbody>${rows}</tbody></table>
      <strong class="energy-line resource-energy${net < 0 ? ' output-deficit' : ''}">${icon('energy')}${escapeHtml(net < 0 ? t('gameplay.production.deficit') : t('gameplay.production.surplus'))} · ${escapeHtml(signed(net))}</strong>
      <p class="field-hint">${escapeHtml(t('gameplay.production.energy', { demand, supply }))}</p>`;
  }

  // Keep the select as the form value. The disclosure expands inside the
  // scrollable dialog so even a short phone viewport can reach every step.
  function outputPickers(form) {
    const sync = [];
    for (const key of OUTPUT_KEYS) {
      const select = form.elements[key];
      if (!select?.options || window.matchMedia('(forced-colors: active)').matches) continue;
      const row = select.parentElement;
      const label = row.querySelector('label');
      const toggle = document.createElement('button');
      toggle.type = 'button';
      toggle.id = select.id + '-toggle';
      toggle.className = 'secondary output-toggle';
      toggle.autofocus = select.autofocus;
      select.autofocus = false;
      select.hidden = true;
      label.htmlFor = toggle.id;
      const choices = document.createElement('div');
      choices.id = select.id + '-choices';
      choices.className = 'output-choices';
      choices.hidden = true;
      choices.setAttribute('role', 'group');
      choices.setAttribute('aria-label', label.textContent);
      toggle.setAttribute('aria-controls', choices.id);
      toggle.setAttribute('aria-expanded', 'false');
      const close = () => {
        choices.hidden = true;
        toggle.setAttribute('aria-expanded', 'false');
      };
      const paint = () => {
        const value = select.selectedOptions[0].textContent;
        toggle.innerHTML = escapeHtml(value) + icon('chevron');
        toggle.setAttribute('aria-label', label.textContent + ' · ' + value);
        for (const button of choices.children) button.setAttribute('aria-pressed', String(button.value === select.value));
      };
      for (const option of select.options) {
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'secondary';
        button.value = option.value;
        button.textContent = option.textContent;
        button.addEventListener('click', () => {
          select.value = option.value;
          close();
          toggle.focus();
          select.dispatchEvent(new Event('change', { bubbles: true }));
        });
        choices.append(button);
      }
      row.append(toggle, choices);
      toggle.addEventListener('click', () => {
        if (!choices.hidden) return close();
        choices.hidden = false;
        toggle.setAttribute('aria-expanded', 'true');
        choices.querySelector('[aria-pressed=true]').focus();
      });
      row.addEventListener('focusout', event => { if (!row.contains(event.relatedTarget)) close(); });
      row.addEventListener('keydown', event => {
        if (choices.hidden) return;
        if (event.key === 'Escape') {
          event.preventDefault();
          close();
          toggle.focus();
        } else if (event.key.startsWith('Arrow')) {
          event.preventDefault();
          const next = ['ArrowUp', 'ArrowLeft'].includes(event.key) ? 'previousElementSibling' : 'nextElementSibling';
          event.target[next]?.focus();
        }
      });
      select.addEventListener('change', paint);
      sync.push(paint);
      paint();
    }
    return () => sync.forEach(paint => paint());
  }

  async function openProduction(planet, opener, field) {
    const source = opener.closest('[data-view]');
    const visible = builtOutputs(planet);
    if (!visible.length || meta('staff-view')) return;
    const path = `/api/planets/${id(planet.id)}/production-settings`;
    const settings = await captureApi(path, { fresh: true });
    if (!opener.isConnected) return;
    if (!settings.ok) return notify({ tone: 'danger', id: 'production', text: settings.error });
    const dialog = document.createElement('dialog');
    dialog.className = 'output-dialog';
    dialog.setAttribute('aria-labelledby', 'output-title');
    dialog.setAttribute('aria-describedby', 'output-help');
    dialog.innerHTML = productionForm(planet, settings.value, visible);
    const form = $('form', dialog);
    const fields = $('fieldset', form);
    const save = $('[type="submit"]', form);
    const balance = $('[data-balance]', form);
    const result = $('[data-result]', form);
    const estimate = $('[data-estimate]', form);
    // The API requires the full six-field snapshot, including dormant settings.
    const read = () => Object.fromEntries(OUTPUT_KEYS.map(key =>
      [key, Number(visible.includes(key) ? form.elements[key].value : settings.value[key] ?? 100)]));
    if (field && visible.includes(field)) form.elements[field].autofocus = true;
    const sync = outputPickers(form);
    const set = values => {
      visible.forEach(key => { form.elements[key].value = String(values[key] ?? 100); });
      sync();
    };
    const initial = read();
    const equal = (a, b) => OUTPUT_KEYS.every(key => a[key] === b[key]);
    let revision = 0, timer, baseline;
    function cancelPreview() {
      revision++;
      clearTimeout(timer);
    }
    function preview(autoBalance = false, delay = 0) {
      cancelPreview();
      const request = revision;
      const values = read();
      save.disabled = autoBalance;
      if (balance) balance.disabled = autoBalance;
      result.textContent = t('gameplay.production.pending');
      estimate.setAttribute('aria-busy', 'true');
      async function calculate() {
        const answer = await captureApi(`/api/planets/${id(planet.id)}/production-preview`, {
          method: 'POST', body: jsonBody({ ...values, autoBalance })
        });
        if (!dialog.open || request !== revision) return;
        save.disabled = false;
        if (balance) balance.disabled = false;
        estimate.removeAttribute('aria-busy');
        if (!answer.ok) {
          estimate.innerHTML = '';
          result.textContent = t('gameplay.production.unavailable');
          return;
        }
        const planned = answer.value;
        if (autoBalance) {
          set(planned.settings);
          // A mine may have finished while the dialog was open. Reprice the
          // displayed split if the server balanced a field we cannot edit.
          if (!equal(read(), planned.settings)) return preview();
        }
        if (equal(initial, planned.settings)) baseline = planned;
        estimate.innerHTML = productionEstimate(baseline, planned);
        result.textContent = autoBalance
          ? (equal(values, planned.settings) ? t('gameplay.production.at_limit') : t('gameplay.production.balanced'))
          : (equal(initial, values) ? t('gameplay.production.unchanged') : '');
      }
      if (delay) timer = setTimeout(calculate, delay);
      else calculate();
    }
    form.addEventListener('change', () => preview(false, 150));
    balance?.addEventListener('click', () => preview(true));
    $('[data-full]', form).addEventListener('click', () => { set({}); preview(); });
    $('[data-reset]', form).addEventListener('click', () => { set(initial); preview(); });
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (save.disabled) return;
      withButtonLock(save, async () => {
        cancelPreview();
        result.textContent = '';
        estimate.removeAttribute('aria-busy');
        if (balance) balance.disabled = true;
        const values = read();
        fields.disabled = true;
        feedback(form, '');
        try {
          await sendOnce(path, values);
        } catch (error) {
          fields.disabled = false;
          if (balance) balance.disabled = false;
          if (dialog.open) preview();
          if (!dialog.open) return notify({ tone: 'danger', id: 'production', text: error.message });
          return feedback(form, error.message, true);
        }
        dialog.close();
        notify({ tone: 'good', id: 'production', text: t('gameplay.production.saved', { name: planet.name }) });
        shell.refresh();
        if (source?.isConnected && source.dataset.view === 'buildings') await loadBuildings(source);
        else if (source) await refreshOverview(source);
      });
    });
    document.body.append(dialog);
    dialog.addEventListener('close', () => { cancelPreview(); dialog.remove(); }, { once: true });
    openDialog(dialog);
    preview();
  }

  // --- Abandoning a colony ---------------------------------------------------

  const BLOCKERS = {
    home_planet: () => t('gameplay.abandon.home_planet'),
    fleets_in_flight: () => t('gameplay.abandon.fleets_in_flight'),
    open_trade: () => t('gameplay.abandon.open_trade'),
    research_running: () => t('gameplay.abandon.research_running'),
    universe_in_maintenance: () => t('gameplay.abandon.universe_in_maintenance')
  };

  /** Shows everything that would be lost, and only then asks for the password. */
  async function openAbandon(planet) {
    let preview;
    try { preview = await api(`/api/planets/${id(planet.id)}/abandon`); }
    catch (error) { return notify({ tone: 'danger', id: 'abandon', text: error.message }); }
    const { losses, blockers } = preview;
    const dialog = document.createElement('dialog');
    dialog.className = 'wide-dialog';
    dialog.setAttribute('aria-labelledby', 'abandon-title');
    const facts = [
      ['buildings', t('gameplay.abandon.buildings', { count: sum(losses.buildings) })],
      ['moons', preview.moonName ? t('gameplay.abandon.moon', { name: preview.moonName, count: sum(losses.moonBuildings) }) : ''],
      ['clock', numeric(losses.openOrders) ? t('gameplay.abandon.orders', { count: numeric(losses.openOrders) }) : ''],
      ['ranking', numeric(losses.points) ? t('gameplay.abandon.points', { count: numeric(losses.points) }) : '']
    ].filter(([, text]) => text);
    const refusals = blockers.map((blocker) => `<li>${icon('warning')}<span>${escapeHtml(BLOCKERS[blocker.kind]?.() ?? blocker.message)}</span></li>`).join('');
    dialog.innerHTML = `<h2 id="abandon-title" dir="auto">${escapeHtml(t('gameplay.abandon.title', { name: preview.name }))}</h2><p>${escapeHtml(t('gameplay.abandon.text', { place: place(preview) }))}</p>
      <h3>${escapeHtml(t('gameplay.abandon.losses'))}</h3>${costList({ metal: losses.metal, crystal: losses.crystal, deuterium: losses.deuterium })}<ul class="fact-list">${facts.map(([symbol, text]) => `<li>${icon(symbol)}<span dir="auto">${escapeHtml(text)}</span></li>`).join('')}</ul>${unitTiles({ ...losses.ships, ...losses.defences, ...losses.missiles }, t('gameplay.abandon.no_units'))}
      ${preview.canAbandon ? `<form method="post" novalidate><div class="field"><label for="abandon-password">${escapeHtml(t('gameplay.abandon.password'))}</label><input id="abandon-password" name="password" type="password" autocomplete="current-password" required aria-describedby="abandon-password-error"><p class="field-error" id="abandon-password-error" hidden></p></div><p class="form-feedback" role="status"></p><div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button><button type="submit" class="danger">${escapeHtml(t('gameplay.abandon.submit'))}</button></div></form>` : `<div class="callout"><strong>${escapeHtml(t('gameplay.abandon.blocked'))}</strong><ul class="fact-list">${refusals}</ul></div><div class="dialog-actions"><button type="button" class="secondary" data-close autofocus>${escapeHtml(t('shell.close'))}</button></div>`}`;
    document.body.append(dialog);
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    const form = $('form', dialog);
    form?.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      withButtonLock($('[type="submit"]', form), async () => {
        const path = `/api/planets/${id(planet.id)}/abandon`;
        try {
          await send(path, { password: form.elements.password.value, commandId: commands.idFor({ path }) });
          commands.settled();
        } catch (error) {
          commands.settled(error);
          form.elements.password.value = '';
          return error.code === 'password_incorrect'
            ? (fieldError(form.elements.password, t('gameplay.abandon.wrong_password')), form.elements.password.focus())
            : feedback(form, error.message, true);
        }
        dialog.close();
        notify({ tone: 'good', id: 'abandon', text: t('gameplay.abandon.done', { name: preview.name }) });
        // The shell chooses another colony, and the page follows it.
        await shell.refresh();
        reloadView();
      });
    });
    openDialog(dialog);
  }
