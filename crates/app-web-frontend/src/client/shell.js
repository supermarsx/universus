  // --- Maintenance ------------------------------------------------------------

  /** Answers of the API while the universe of the player cannot be played. */
  const UNIVERSE_SHUT = {
    universe_maintenance: () => [t('shell.maintenance.title'), t('shell.maintenance.text')],
    universe_not_open: () => [t('shell.not_open.title'), t('shell.not_open.text')],
    universe_closed: () => [t('shell.universe_closed.title'), t('shell.universe_closed.text')]
  };

  /** The text for this language from `{ 'en-US': ... }`, or nothing. */
  const localText = (notice) => String(notice?.[language] || notice?.['en-US'] || '');

  /**
   * Puts the maintenance page in place of the current one. The address stays,
   * so the page opens by itself once the universe is back. Account pages keep
   * working: signing in and privacy do not depend on the universe.
   */
  function showUniverseShut({ code, notice }) {
    const main = $('#main');
    if (!main || $('.universe-shut', main) || window.location.pathname.startsWith('/account/')) return;
    const [title, text] = UNIVERSE_SHUT[code]();
    const announcement = localText(notice);
    realtime.stop();
    $('#resource-bar')?.classList.add('is-stale');
    $('#link-state').hidden = true;
    // Without an answer there is nothing to show in the bar at the top.
    if (!colony.current) ['#resource-bar', '#colony-switcher'].forEach((id) => { $(id).hidden = true; });
    const incident = $('#incident-notice');
    main.innerHTML = `<section id="content" class="universe-shut" tabindex="-1" aria-labelledby="shut-title"><h1 id="shut-title">${escapeHtml(title)}</h1><p>${escapeHtml(text)}</p>${announcement ? `<p class="callout" dir="auto">${escapeHtml(announcement)}</p>` : ''}<div class="button-row"><button type="button" data-check>${escapeHtml(t('shell.maintenance.check'))}</button><a class="button secondary" href="/account/settings">${escapeHtml(t('shell.settings'))}</a></div><p class="form-feedback" role="status"></p></section>`;
    const page = $('.universe-shut', main);
    // An incident may be the reason, so its notice stays.
    if (incident) page.append(incident);
    page.focus({ preventScroll: true });
    const check = async () => {
      const answer = await captureApi('/api/planets');
      if (answer.ok) window.location.reload();
      return answer;
    };
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') check();
    }, 60000);
    signedOutHandlers.add(() => window.clearInterval(timer));
    const button = $('[data-check]', page);
    button.addEventListener('click', () => withButtonLock(button, async () => {
      const answer = await check();
      if (!answer.ok) feedback(page, UNIVERSE_SHUT[answer.code] ? t('shell.maintenance.still') : answer.error, true);
    }));
  }

  // --- Shell: colony, resources, connection ---------------------------------

  /**
   * The chosen colony, shared by all pages of a tab. A page reads
   * `colony.current` and hears of a change as `universus:colony`.
   */
  const colony = (() => {
    const KEY = 'universus.colony';
    let list = [];
    let current = null;

    const remembered = () => {
      const wanted = new URLSearchParams(window.location.search).get('planet');
      if (wanted) return wanted;
      try { return window.sessionStorage.getItem(KEY); } catch (_) { return null; }
    };

    function set(id) {
      const next = list.find((planet) => String(planet.id) === String(id));
      if (!next || (current && String(current.id) === String(next.id))) return;
      current = next;
      try { window.sessionStorage.setItem(KEY, String(next.id)); } catch (_) { /* private mode */ }
      document.dispatchEvent(new CustomEvent('universus:colony', { detail: next }));
    }

    function update(planets) {
      const id = current?.id ?? remembered();
      list = planets;
      const next = planets.find((planet) => String(planet.id) === String(id)) || planets[0] || null;
      if (current && next && String(current.id) === String(next.id)) current = next;
      else if (next) set(next.id);
      else current = null;
    }

    return { set, update, remembered, get current() { return current; }, get list() { return list; } };
  })();

  const coordinates = (planet) => `[${numeric(planet.galaxy)}:${numeric(planet.system)}:${numeric(planet.position)}]`;

  const shell = (() => {
    const REFRESH_EVERY = 60000;
    let bar;
    let snapshot = null;
    let refreshing = null;
    let popover;

    function drawColonies() {
      const switcher = $('#colony-switcher');
      const planet = colony.current;
      $('[data-name]', switcher).textContent = planet ? planet.name : t('shell.colony.none');
      $('[data-coordinates]', switcher).textContent = planet ? coordinates(planet) : '';
      $('.colony-button [data-globe]', switcher).outerHTML = globe(planet);
      const choices = $('[data-colonies]', switcher);
      const focused = document.activeElement?.dataset?.colony;
      choices.innerHTML = colony.list.map((item) => `<li><button type="button" class="colony-choice" data-colony="${escapeHtml(item.id)}"${item === planet ? ' aria-current="true"' : ''}>${globe(item)}<span class="colony-text"><strong dir="auto">${escapeHtml(item.name)}</strong><small>${coordinates(item)}</small></span></button></li>`).join('');
      if (focused) $$('[data-colony]', choices).find((button) => button.dataset.colony === focused)?.focus();
    }

    /** Amounts between two answers grow by the known rate, up to the storage. */
    function drawResources() {
      if (!snapshot) return;
      const hours = (serverNow() - snapshot.at) / 3600000;
      ['metal', 'crystal', 'deuterium'].forEach((name) => {
        const cell = $(`[data-resource="${name}"]`, bar);
        const stock = numeric(snapshot.planet[name]);
        const rate = numeric(snapshot.projection.productionPerHour?.[name]);
        const cap = numeric(snapshot.projection.storageCap?.[name]);
        // Production stops at the cap, but loot may lie above it.
        const amount = Math.floor(rate > 0 ? Math.max(stock, Math.min(cap, stock + rate * hours)) : Math.max(0, stock + rate * hours));
        const full = cap > 0 && amount >= cap;
        write(cell, amount, full ? t('shell.resource.full') : t('shell.resource.rate', { rate: `${rate < 0 ? '−' : '+'}${formatCompact(Math.abs(rate))}` }));
        cell.classList.toggle('is-full', full);
        cell.title = t('shell.resource.detail', { name: RESOURCE_LABELS[name](), amount, cap, rate: signed(rate) });
        $('progress', cell).value = cap ? Math.min(100, amount / cap * 100) : 0;
      });
      const energy = snapshot.projection.energy || {};
      const energyCell = $('[data-resource="energy"]', bar);
      write(energyCell, numeric(energy.net), numeric(energy.net) < 0 ? t('shell.resource.energy_short') : t('shell.resource.energy_of', { supply: formatCompact(energy.supply) }));
      energyCell.classList.toggle('is-short', numeric(energy.net) < 0);
      energyCell.title = t('shell.resource.energy_detail', { supply: numeric(energy.supply), demand: numeric(energy.demand) });
      if (snapshot.darkMatter !== null) write($('[data-resource="darkMatter"]', bar), snapshot.darkMatter, '');
    }

    function write(cell, amount, note) {
      const strong = $('[data-amount]', cell);
      if (strong.dataset.shown !== String(amount)) {
        strong.dataset.shown = String(amount);
        // Ten digits and more do not fit; the title of the cell has them all.
        strong.classList.toggle('is-long', Math.abs(amount) >= 1e9);
        strong.innerHTML = `<span class="full-amount">${formatNumber(amount)}</span><span class="short-amount">${formatCompact(amount)}</span>`;
      }
      const small = $('[data-rate]', cell);
      if (small.textContent !== note) small.textContent = note;
    }

    /** Asks for the current state. Calls that overlap share one answer. */
    function refresh() {
      refreshing ||= load().finally(() => { refreshing = null; });
      return refreshing;
    }

    async function load() {
      captureApi('/api/notifications/unread-count').then((answer) => {
        if (answer.ok) drawUnread(numeric(answer.value?.count ?? answer.value?.unreadCount ?? answer.value));
      });
      try {
        const [planets, account] = await Promise.all([api('/api/planets'), captureApi('/api/account/resources')]);
        colony.update(planets);
        drawColonies();
        const planet = colony.current;
        if (planet) {
          const projection = await api(`/api/planets/${encodeURIComponent(planet.id)}/resources`);
          snapshot = { planet, projection, at: serverNow(), darkMatter: account.ok ? numeric(account.value.darkMatter) : null };
          drawResources();
        }
        bar.classList.remove('is-stale');
        bar.setAttribute('aria-busy', 'false');
      } catch (error) {
        bar.setAttribute('aria-busy', 'false');
        if (signedOut || $('.universe-shut')) return;
        // Old amounts stay, marked as old. A guess would be worse.
        bar.classList.add('is-stale');
        if (!colony.current) $('#colony-switcher [data-name]').textContent = t('shell.colony.unknown');
        if (error.code === 'account_restricted') {
          window.clearInterval(refreshTimer);
          notify({ tone: 'warn', id: 'restricted', title: t('shell.restricted.title'), text: t('shell.restricted.text'), action: { label: t('shell.restricted.action'), run: () => window.location.assign('/account/privacy') } });
        }
      }
    }

    function drawUnread(count) {
      const link = $('#alerts-link');
      const badge = $('[data-count]', link);
      badge.hidden = count < 1;
      badge.textContent = count > 99 ? '99+' : String(count);
      link.setAttribute('aria-label', count ? t('shell.alerts_unread', { count }) : t('shell.alerts'));
    }

    function drawLink({ state, failures }) {
      const button = $('#link-state');
      const labels = {
        connecting: () => t('shell.link.connecting'),
        live: () => t('shell.link.live'),
        reconnecting: () => t('shell.link.reconnecting'),
        offline: () => t('shell.link.offline')
      };
      if (!labels[state]) return;
      button.dataset.state = state;
      $('[data-label]', button).textContent = labels[state]();
      const down = state === 'offline' || (state === 'reconnecting' && failures >= 2);
      if (state === 'live') $$('.notice', $('#notices')).filter((notice) => notice.dataset.notice === 'link').forEach((notice) => notice.remove());
      else if (down && !$('#notices [data-notice="link"]') && !drawLink.told) {
        // Once per outage; the lamp keeps showing the state.
        drawLink.told = true;
        notify({ tone: 'warn', id: 'link', title: t('shell.link.lost_title'), text: t('shell.link.lost_text'), action: { label: t('shell.link.retry'), run: realtime.retryNow } });
      }
      if (state === 'live') drawLink.told = false;
    }

    let refreshTimer = 0;

    function start() {
      bar = $('#resource-bar');
      $$('[data-popover]').forEach((button) => wirePopover(button));
      $('#menu-button')?.addEventListener('click', () => openDialog($('#menu-dialog')));
      $('#logout-button')?.addEventListener('click', logOut);
      if (!bar) return;
      popover = wirePopover($('.colony-button'), (panel) => $('[aria-current="true"]', panel)?.focus());
      $('#colony-panel').addEventListener('click', (event) => {
        const choice = event.target.closest('[data-colony]');
        if (!choice) return;
        colony.set(choice.dataset.colony);
        popover.close();
        $('.colony-button').focus();
      });
      $('#colony-panel').addEventListener('keydown', (event) => {
        const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
        if (!step) return;
        event.preventDefault();
        const choices = $$('[data-colony]', event.currentTarget);
        choices[(choices.indexOf(document.activeElement) + step + choices.length) % choices.length]?.focus();
      });
      // Pages with a colony list of their own keep it in step.
      document.addEventListener('change', (event) => {
        if (event.target.matches('select[name="planetId"]')) colony.set(event.target.value);
      });
      document.addEventListener('universus:colony', () => { drawColonies(); refresh(); });
      realtime.onState(drawLink);
      $('#link-state').addEventListener('click', realtime.retryNow);
      realtime.on(refresh);
      window.setInterval(drawResources, 1000);
      refreshTimer = window.setInterval(() => {
        if (document.visibilityState === 'visible') refresh();
      }, REFRESH_EVERY);
      signedOutHandlers.add(() => window.clearInterval(refreshTimer));
      refresh();
      // A look by staff gets no live events; it reads what the API shows.
      if (!meta('staff-view')) realtime.start();
    }

    return { start, refresh };
  })();

