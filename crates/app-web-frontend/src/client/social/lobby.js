  // A lobby is an account directory. Only a successful enter replaces this session.
  function lobbyStatus(world) {
    if (world.review === 'pending') return statusChip(t('prizes.pending'), 'warn');
    if (world.review === 'rejected') return statusChip(t('prizes.refused'), 'danger');
    if (world.season?.ended || world.access === 'ended') return statusChip(t('shell.ended'), 'locked');
    if (world.state === 'maintenance') return statusChip(t('shell.maintenance.title'), 'warn');
    if (world.nextOpenAt) return statusChip(t('public.rules.next_open') + ' · ' + formatDateTime(world.nextOpenAt * 1000), 'warn');
    if (world.joined && (world.launchPending || world.access === 'pending')) return statusChip(t('prizes.waiting'), 'warn');
    if (world.joined && !world.canEnter && !world.current) return statusChip(t('prizes.lobby_unavailable'), 'locked');
    if (!world.joined && world.registrationOpen === false) return statusChip(t('public.intro.closed'), 'locked');
    if (!world.joined && world.preregistration) return statusChip(t('prizes.prejoin'));
    return world.joined ? '' : statusChip(t('public.rules.open'), 'good');
  }

  function lobbyCard(world, terms) {
    const e = escapeHtml, season = world.season;
    const when = season ? [season.startsAtUnix, season.endsAtUnix].map(n => formatDateTime(n * 1000)).join(' – ')
      : world.launchAt ? t('public.rules.launch') + ' · ' + formatDateTime(world.launchAt * 1000) : '';
    const action = world.preregistration ? t('prizes.prejoin') : t('prizes.lobby_join');
    const play = world.home ? t('prizes.lobby_return') : t('prizes.enter', { name: world.username });
    const pass = season?.price && (!world.joined || world.access === 'pass');
    const copy = [world.description, season?.description, world.signupAnnouncement].filter(Boolean);
    return `<article class="panel lobby-world" data-world="${Number(world.universeId)}" tabindex="-1" aria-labelledby="world-name-${Number(world.universeId)}">
      <div class="lobby-kind">${icon(season ? 'trophy' : 'galaxy')}${e(season ? t('prizes.lobby_seasonal') : t('prizes.lobby_regular'))}
        ${world.home ? statusChip(t('prizes.lobby_home')) : ''}${world.current ? statusChip(t('prizes.lobby_current'), 'good') : ''}</div>
      <h2 id="world-name-${Number(world.universeId)}" dir="auto">${e(world.name)}</h2>
      ${season ? `<strong dir="auto">${e(season.name)}</strong>` : ''}
      ${when ? `<small>${e(when)}</small>` : ''}
      <div class="lobby-tags">${statusChip(formatNumber(world.speed) + '×')}
        ${statusChip(t('public.rules.players') + ' · ' + formatNumber(world.playerCount))}${lobbyStatus(world)}
        ${!world.joined && world.invitationOnly ? statusChip(t('public.rules.invitation')) : ''}
        ${!world.joined && world.approvalRequired ? statusChip(t('prizes.approval')) : ''}</div>
      ${world.username ? `<p class="lobby-alias">${icon('account')}<bdi>${e(world.username)}</bdi></p>` : ''}
      ${[...new Set(copy)].map(text => `<p dir="auto">${e(text)}</p>`).join('')}
      ${pass ? `<p class="field-hint">${e(t('prizes.pass', { amount: formatNumber(season.price) }))}</p>` : ''}
      <div class="lobby-actions">
        <details class="signup-rules"><summary>${e(t('public.rules.title'))}</summary><div data-rules></div></details>
        ${world.canJoin && !world.joined ? worldRegistrationForm(world, terms, action, t('social.player')) : ''}
        ${world.current ? `<a class="button" href="/overview">${e(t('page.overview'))}</a>`
          : world.canEnter ? `<button type="button" data-play>${e(play)}</button>` : ''}
        ${world.current || world.canEnter ? `<button type="button" class="secondary compact-button" data-prefer aria-pressed="false" aria-label="${e(t('prizes.lobby_prefer') + ' · ' + world.name)}">${e(t('prizes.lobby_prefer'))}</button>` : ''}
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
      const priority = world => world.current ? 0 : world.home ? 1 : world.joined ? 2 : 3;
      const ordered = [...worlds].sort((a,b) => priority(a) - priority(b) || a.name.localeCompare(b.name, language));
      root.innerHTML = `<section class="panel lobby-tools">
        <p>${e(t('prizes.intro'))}</p>
        ${!info.eligible ? `<p class="field-hint">${e(t('prizes.lobby_ineligible'))}</p>` : ''}
        <div class="lobby-start">
          <button type="button" class="secondary compact-button" data-prefer aria-pressed="false">${e(t('prizes.lobby_default'))}</button>
          <span data-preferred role="status"></span>
        </div>
        <p class="form-feedback" role="status"></p>
        <div class="lobby-controls">
          <label>${e(t('prizes.lobby_search'))}<input type="search" data-find autocomplete="off"></label>
          <label>${e(t('prizes.lobby_filter'))}<select data-filter>${filters.map(([key,label])=>`<option value="${key}">${e(label)}</option>`).join('')}</select></label>
          <button type="button" class="secondary" data-refresh>${icon('refresh')}${e(t('shell.view.refresh'))}</button>
        </div>
      </section>
      <p class="lobby-count" role="status"></p>
      <div class="lobby-grid">${ordered.map(world => lobbyCard(world, terms)).join('')}</div>`;
      const cards = $$('.lobby-world', root);
      const tools = $('.lobby-tools', root);
      const search = $('[data-find]', tools), select = $('[data-filter]', tools);
      const applyFilter = () => {
        const term = search.value.trim().toLocaleLowerCase(language);
        const match = filters.find(([key]) => key === select.value)[2];
        let count = 0;
        cards.forEach((card, i) => {
          const world = ordered[i];
          const text = [world.name, world.username, world.season?.name, world.universeId].join(' ');
          card.hidden = !match(world) || !text.toLocaleLowerCase(language).includes(term);
          if (!card.hidden) count++;
        });
        $('.lobby-count', root).textContent = count ? t('gameplay.of', { amount: count, total: cards.length }) : t('prizes.lobby_empty');
      };
      const paintPreference = () => {
        const chosen = worlds.find(w => w.universeId === preference);
        for (const button of $$('[data-prefer]', root)) {
          const id = Number(button.closest('[data-world]')?.dataset.world) || null;
          button.setAttribute('aria-pressed', String(preference === id));
        }
        $('[data-preferred]', tools).textContent = unavailable ? t('prizes.lobby_fallback')
          : t('prizes.lobby_destination', { name: chosen?.name || t('page.lobby') });
      };
      paintPreference();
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
      for (const button of $$('[data-prefer]', root)) {
        const card = button.closest('[data-world]');
        const universeId = card ? Number(card.dataset.world) : null;
        button.addEventListener('click', () => run(button, card || tools, async () => {
          const result = await send('/api/lobby/preference', { universeId });
          preference = result.preferredUniverseId;
          unavailable = false;
          paintPreference();
        }));
      }
      cards.forEach((card, index) => {
        const world = ordered[index];
        const rules = $('.signup-rules', card);
        rules.addEventListener('toggle', () => {
          const details = $('[data-rules]', rules);
          if (rules.open && !details.childElementCount) details.innerHTML = registrationRules(world, false, true);
        });
        const form = $('form', card), play = $('[data-play]', card);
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
