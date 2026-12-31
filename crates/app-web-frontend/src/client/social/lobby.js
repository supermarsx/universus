  // A lobby is an account directory. Only a successful enter replaces this session.
  function lobbyStatus(world) {
    if (world.review === 'pending') return statusChip(t('prizes.pending'), 'warn');
    if (world.review === 'rejected') return statusChip(t('prizes.refused'), 'danger');
    if (world.season?.ended || world.access === 'ended') return statusChip(t('shell.ended'), 'locked');
    if (world.state === 'closed') return statusChip(t('shell.universe_closed.title'), 'locked');
    if (world.state === 'maintenance') return statusChip(t('shell.maintenance.title'), 'warn');
    if (world.nextOpenAt) return statusChip(t('public.rules.next_open') + ' · ' + formatDateTime(world.nextOpenAt * 1000), 'warn');
    if (world.joined && (world.launchPending || world.access === 'pending')) return statusChip(t('prizes.waiting'), 'warn');
    if (world.joined && !world.canEnter && !world.current) return statusChip(t('prizes.lobby_unavailable'), 'locked');
    if (!world.joined && world.registrationOpen === false) return statusChip(t('public.intro.closed'), 'locked');
    if (world.canJoin) return '';
    return world.joined ? '' : statusChip(t('public.rules.open'), 'good');
  }

  function lobbyHighlights(world) {
    const rules = world.rules || {};
    const escape = escapeHtml;
    const values = [];
    const add = (symbol, label, value) => values.push(`<span>${icon(symbol)}${escape(label)} <b>${escape(value)}</b></span>`);
    const percent = new Intl.NumberFormat(language, { style:'percent', maximumFractionDigits:2 });
    const debris = rules['combat.debris_field_percentage'];
    if (Number.isFinite(debris)) add('debris', t('public.rules.debris'), percent.format(debris));
    for (const [key, symbol, label] of [
      ['fleet.acs_enabled','alliance',t('public.rules.joint')],
      ['combat.noob_protection_enabled','defences',t('public.rules.protection')],
      ['vacation.enabled','nav-vacation',t('public.rules.vacation')]
    ]) {
      if (typeof rules[key] === 'boolean') add(symbol, label, t(rules[key] ? 'public.rules.enabled' : 'public.rules.disabled'));
    }
    if (world.paidBoosts) values.push(`<span>${icon('shop')}${escape(t('shell.boosts_' + world.paidBoosts))}</span>`);
    if (world.playHours?.windows?.length) {
      const weekday = new Intl.DateTimeFormat(language, { weekday:'short', timeZone:'UTC' });
      const windows = world.playHours.windows.map(slot => {
        const days = slot.days.map(day => weekday.format(Date.UTC(2024, 0, day))).join(', ');
        return `${days} ${slot.start}–${slot.end}`;
      });
      add('clock', t('public.rules.play_hours'), windows.join(' · ') + ' ' + world.playHours.timeZone);
    }
    return values.length ? `<div class="lobby-highlights">${values.join('')}</div>` : '';
  }

  function lobbyCard(world, terms) {
    const e = escapeHtml, season = world.season;
    const when = season ? [season.startsAtUnix, season.endsAtUnix].map(n => formatDateTime(n * 1000)).join(' – ')
      : world.launchAt ? t('public.rules.launch') + ' · ' + formatDateTime(world.launchAt * 1000) : '';
    const action = world.preregistration ? t('prizes.prejoin') : t('prizes.lobby_join');
    const play = world.home ? t('prizes.lobby_return') : t('prizes.enter', { name: world.username });
    const resume = world.current && world.state === 'online' && !world.nextOpenAt &&
      !world.launchPending && world.access !== 'pending' && world.access !== 'ended' && !season?.ended;
    const pass = season?.price && (!world.joined || world.access === 'pass');
    const copy = [world.description, season?.description, world.signupAnnouncement].filter(Boolean);
    const metric = (label, value) => `<div><dt>${e(label)}</dt><dd>${e(value)}</dd></div>`;
    const number = new Intl.NumberFormat(language, { maximumFractionDigits: 6 });
    const factor = (key, label) => Number.isFinite(world.rules?.[key])
      ? metric(label, number.format(world.rules[key]) + '×') : '';
    const created = !world.launchAt && world.createdAt && new Intl.DateTimeFormat(language, { dateStyle:'medium', timeZone:'UTC' }).format(world.createdAt * 1000);
    const progress = world.progress;
    const fleet = world.fleetFactor ?? (world.fleetSpeedMultiplierMilli ?? 1000) / 1000;
    const scene = season ? 'season' : ['moon','orbit','fleet','station'][Number(world.universeId) % 4];
    return `<article class="panel lobby-world" data-world="${Number(world.universeId)}" tabindex="-1" aria-labelledby="world-name-${Number(world.universeId)}">
      <div class="lobby-summary">
        <div class="lobby-scene lobby-${scene}" aria-hidden="true"></div>
        <div class="lobby-identity">
          <h3 id="world-name-${Number(world.universeId)}" dir="auto">${e(world.name)}</h3>
          <div class="lobby-kind">${e(t(season ? 'prizes.lobby_seasonal' : 'prizes.lobby_regular'))}
            ${world.home ? `<span>· ${e(t('prizes.lobby_home'))}</span>` : ''}</div>
          ${created ? `<small>${e(t('public.intro.created'))} · ${e(created)}</small>` : ''}
          ${world.username && !progress ? `<div class="lobby-alias">${icon('account')}<bdi>${e(world.username)}</bdi></div>` : ''}
          ${season ? `<strong dir="auto">${e(season.name)}</strong>` : ''}
        </div>
        <dl class="lobby-metrics">
          ${metric(t('public.rules.players'), formatNumber(world.playerCount))}
          ${metric(t('prizes.speed'), formatNumber(world.speed) + '×')}
          ${metric(t('prizes.local_fleet'), number.format(fleet) + '×')}
          ${factor('gameplay.overall_multiplier', t('public.rules.overall_multiplier'))}
          ${factor('resources.production_multiplier', t('public.rules.production'))}
          ${factor('buildings.time_multiplier', t('public.rules.build_time'))}
          ${factor('research.time_multiplier', t('public.rules.research_time'))}
        </dl>
        <div class="lobby-entry">
          ${resume ? `<span class="lobby-playing">${e(t('prizes.lobby_current'))}</span><a class="button" href="/overview">${e(t('prizes.resume'))}</a>`
            : world.canEnter ? `<button type="button" data-play>${e(play)}</button>` : ''}
          ${world.canJoin && !world.joined ? `<button type="button" data-signup aria-expanded="false" aria-controls="join-${Number(world.universeId)}">${e(action)}</button>` : ''}
          <button class="secondary compact-button" type="button" data-rules-toggle aria-expanded="false" aria-controls="rules-${Number(world.universeId)}">${icon('info')}${e(t('public.rules.title'))}</button>
        </div>
      </div>
      ${progress ? `<div class="lobby-progress">
        <strong>${icon('account')}<bdi>${e(world.username)}</bdi></strong>
        <dl>
          ${metric(t('social.points'), formatNumber(progress.points))}
          ${metric(t('prizes.planets'), formatNumber(progress.planets))}
          ${metric(t('page.moons'), formatNumber(progress.moons))}
        </dl>
      </div>` : ''}
      ${lobbyHighlights(world)}
      <div class="lobby-meta">
        ${lobbyStatus(world)}
        ${!world.joined && world.invitationOnly ? statusChip(t('public.rules.invitation')) : ''}
        ${!world.joined && world.approvalRequired ? statusChip(t('prizes.approval')) : ''}
        ${when ? `<small>${e(when)}</small>` : ''}
        ${pass ? `<strong>${e(t('prizes.pass', { amount: formatNumber(season.price) }))}</strong>` : ''}
      </div>
      ${[...new Set(copy)].map(text => `<p dir="auto">${e(text)}</p>`).join('')}
      <div class="lobby-actions">
        <details class="signup-rules" id="rules-${Number(world.universeId)}"><summary hidden>${e(t('public.rules.title'))}</summary><div data-rules></div></details>
        ${world.canJoin && !world.joined ? `<div id="join-${Number(world.universeId)}">${worldRegistrationForm(world, terms, action, t('social.player'))}</div>` : ''}
      </div>
      <p role="status" class="form-feedback"></p>
    </article>`;
  }

  async function loadLobby(root, focusWorld = null) {
    if (meta('staff-view')) {
      root.innerHTML = `<p class="panel">${escapeHtml(t('shell.staff_view.text'))}</p>`;
      return finish(root);
    }
    const auto = query().get('auto') === '1';
    if (auto) window.history.replaceState(window.history.state, '', '/lobby');
    try {
      const info = await api('/api/lobby', { fresh: true, cache: 'no-store' });
      if (!root.isConnected) return;
      const { worlds, terms } = info;
      let preference = info.preferredUniverseId ?? null;
      let unavailable = preference !== null && !worlds.some(w => w.universeId === preference && (w.current || w.canEnter));
      const enter = async world => {
        await send('/api/lobby/enter', { universeId: world.universeId });
        leaveSession('/overview');
      };
      if (auto && preference !== null) {
        const destination = worlds.find(w => w.universeId === preference);
        if (destination?.canEnter && !destination.current) {
          try { await enter(destination); return; }
          catch { unavailable = true; }
        }
      }
      const e = escapeHtml;
      const filters = [
        ['all', t('prizes.lobby_all'), () => true], ['joined', t('prizes.lobby_joined'), w => w.joined],
        ['join', t('prizes.lobby_available'), w => w.canJoin], ['season', t('prizes.lobby_seasonal'), w => w.season],
        ['regular', t('prizes.lobby_regular'), w => !w.season], ['soon', t('prizes.prejoin'), w => w.preregistration]
      ];
      const priority = world => world.current ? 0 : world.home ? 1 : world.joined ? 2 : world.canJoin ? 3 : 4;
      const ordered = [...worlds].sort((a,b) => priority(a) - priority(b) || a.name.localeCompare(b.name, language));
      const mine = ordered.filter(w => w.joined), others = ordered.filter(w => !w.joined);
      const group = (key, rows) => rows.length ? `<section class="lobby-group">
        <h2>${e(t(key === 'discover' ? 'prizes.discover' : 'prizes.lobby_joined'))} <span>${rows.length}</span></h2>
        ${key === 'discover' ? `<p>${e(t(info.eligible ? 'prizes.intro' : 'prizes.lobby_ineligible'))}</p>` : ''}
        ${rows.map(world => lobbyCard(world, terms)).join('')}
      </section>` : '';
      const state = root.lobbyFilters || {};
      root.innerHTML = `<div class="lobby-directory${ordered.length === 1 ? ' lobby-single' : ''}">
        <section class="lobby-tools">
          <div class="lobby-controls">
            <label ${ordered.length < 2 ? 'hidden' : ''}><span class="sr-only">${e(t('prizes.lobby_search'))}</span><input type="search" data-find autocomplete="off" placeholder="${e(t('prizes.lobby_search'))}"></label>
            <label ${ordered.length < 2 ? 'hidden' : ''}><span class="sr-only">${e(t('prizes.lobby_filter'))}</span><select data-filter>${filters.map(([key,label])=>`<option value="${key}">${e(label)}</option>`).join('')}</select></label>
            <label class="lobby-start" ${mine.length < 2 && !preference ? 'hidden' : ''}>${e(t('prizes.lobby_prefer'))}
              <select data-prefer><option value="">${e(t('page.lobby'))}</option>
                ${mine.filter(w => w.current || w.canEnter || preference === w.universeId).map(w=>`<option value="${Number(w.universeId)}" ${w.current || w.canEnter ? '' : 'disabled'}>${e(w.name)}</option>`).join('')}
              </select>
            </label>
            <button type="button" class="secondary" data-refresh title="${e(t('shell.view.refresh'))}" aria-label="${e(t('shell.view.refresh'))}">${icon('refresh')}</button>
          </div>
          <p data-preferred role="status"></p><p class="form-feedback" role="status"></p>
        </section>
        <p class="lobby-count" role="status"></p>
        ${group('lobby_joined', mine)}${group('discover', others)}
      </div>`;
      const cards = $$('.lobby-world', root);
      const tools = $('.lobby-tools', root);
      const search = $('[data-find]', tools), select = $('[data-filter]', tools);
      const applyFilter = () => {
        root.lobbyFilters = { term: search.value, filter: select.value };
        const term = search.value.trim().toLocaleLowerCase(language);
        const match = filters.find(([key]) => key === select.value)[2];
        let count = 0;
        cards.forEach((card, i) => {
          const world = ordered[i];
          const text = [world.name, world.username, world.season?.name, world.universeId].join(' ');
          card.hidden = !match(world) || !text.toLocaleLowerCase(language).includes(term);
          if (!card.hidden) count++;
        });
        for (const group of $$('.lobby-group', root)) {
          const n = $$('.lobby-world:not([hidden])', group).length;
          group.hidden = !n;
          $('h2 span', group).textContent = formatNumber(n);
        }
        $('.lobby-count', root).textContent = count ? '' : t('prizes.lobby_empty');
      };
      const destination = $('[data-prefer]', tools);
      const paintPreference = (saved = false) => {
        const chosen = mine.find(w => w.universeId === preference);
        destination.value = chosen ? String(preference) : '';
        $('[data-preferred]', tools).textContent = unavailable ? t('prizes.lobby_fallback')
          : saved ? t('prizes.lobby_destination', { name: chosen?.name || t('page.lobby') }) : '';
      };
      paintPreference();
      if (!focusWorld && ordered.length > 1) {
        search.value = state.term || '';
        select.value = state.filter || 'all';
      }
      applyFilter();
      search.addEventListener('input', applyFilter);
      select.addEventListener('change', applyFilter);
      let busy = false;
      $('[data-refresh]', tools).addEventListener('click', () => {
        if (!busy) loadLobby(root);
      });
      function run(button, area, task) {
        if (busy) return;
        busy = true;
        return withButtonLock(button, async () => {
          feedback(area, '');
          try { await task(); }
          catch (error) {
            feedback(area, ({ season_duplicate: t('prizes.duplicate'), season_unavailable: t('prizes.unavailable') })[error.code] || error.message, true);
          } finally { busy = false; }
        });
      }
      destination.addEventListener('change', async () => {
        const universeId = Number(destination.value) || null;
        if (busy) return paintPreference();
        destination.disabled = true;
        busy = true;
        feedback(tools, '');
        try {
          const result = await send('/api/lobby/preference', { universeId });
          preference = result.preferredUniverseId;
          unavailable = false;
          paintPreference(true);
        } catch (error) {
          paintPreference();
          feedback(tools, error.message, true);
        } finally { destination.disabled = false; busy = false; }
      });
      cards.forEach((card, index) => {
        const world = ordered[index];
        const rules = $('.signup-rules', card);
        rules.addEventListener('toggle', () => {
          const details = $('[data-rules]', rules);
          if (rules.open && !details.childElementCount) details.innerHTML = registrationRules(world, false, true);
        });
        const form = $('form', card), play = $('[data-play]', card);
        for (const [toggle, panel] of [
          [$('[data-rules-toggle]', card), rules],
          [$('[data-signup]', card), form?.closest('details')]
        ]) {
          if (!toggle || !panel) continue;
          toggle.addEventListener('click', () => {
            panel.open = !panel.open;
            if (panel.open && panel !== rules) form.elements.username.focus();
          });
          panel.addEventListener('toggle', () => toggle.setAttribute('aria-expanded', String(panel.open)));
        }
        form?.addEventListener('submit', event => {
          event.preventDefault();
          const body = worldRegistrationBody(world, terms, form.elements);
          run($('[type="submit"]', form), card, async () => {
            if (await withIdentity(() => send('/api/lobby/join', body), '/lobby')) await loadLobby(root, world.universeId);
          });
        });
        play?.addEventListener('click', () => run(play, card, async () => {
          if (await confirmAction({ title: world.name, text: t('prizes.switch', { name: world.username, world: world.name }), confirm: play.textContent })) await enter(world);
        }));
        if (world.universeId === focusWorld) card.focus();
      });
      finish(root);
    } catch (error) { failure(root, error, () => loadLobby(root)); }
  }
