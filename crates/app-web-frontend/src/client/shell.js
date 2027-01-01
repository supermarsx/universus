  // --- Maintenance ------------------------------------------------------------

  /** Answers of the API while the universe of the player cannot be played. */
  const UNIVERSE_SHUT = {
    universe_outside_hours: next => [t('refusals.universe_outside_hours'), t('shell.hours.next', { time: formatDateTime(next * 1000) })],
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
  function showUniverseShut({ code, notice, nextOpenAt }) {
    const main = $('#main');
    if (!main || window.location.pathname === '/lobby' || window.location.pathname.startsWith('/account/')) return;
    const [title, text] = UNIVERSE_SHUT[code](nextOpenAt);
    const current = $('.universe-shut', main);
    if (current) {
      $('h1', current).textContent = title;
      $('p', current).textContent = text;
      return;
    }
    const announcement = localText(notice);
    realtime.stop();
    $('#resource-bar')?.classList.add('is-stale');
    $('#link-state').hidden = true;
    // Without an answer there is nothing to show in the bar at the top.
    if (!colony.current) ['#resource-bar', '#colony-switcher'].forEach((id) => { $(id).hidden = true; });
    const incident = $('#incident-notice');
    main.innerHTML = `<section id="content" class="universe-shut" tabindex="-1" aria-labelledby="shut-title"><h1 id="shut-title">${escapeHtml(title)}</h1><p>${escapeHtml(text)}</p>${announcement ? `<p class="callout" dir="auto">${escapeHtml(announcement)}</p>` : ''}<div class="button-row"><button type="button" data-check>${escapeHtml(t('shell.maintenance.check'))}</button><a class="button secondary" href="/lobby">${escapeHtml(t('page.lobby'))}</a><a class="button secondary" href="/account/settings">${escapeHtml(t('shell.settings'))}</a></div><p class="form-feedback" role="status"></p></section>`;
    const page = $('.universe-shut', main);
    // An incident may be the reason, so its notice stays.
    if (incident) page.append(incident);
    page.focus({ preventScroll: true });
    const check = async () => {
      const answer = await captureApi('/api/planets', { fresh: true });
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
      if (!answer.ok) feedback(page, answer.code !== 'universe_outside_hours' && UNIVERSE_SHUT[answer.code] ? t('shell.maintenance.still') : answer.error, true);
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
      if (current && next && String(current.id) === String(next.id)) {
        const changed = current.latestBattleAt !== next.latestBattleAt;
        current = next;
        if (changed) document.dispatchEvent(new CustomEvent('universus:aftermath', { detail: next }));
      } else if (next) set(next.id);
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
    // One active read and one pending refresh per badge. An event received
    // during a request needs a later snapshot, even after an unsuccessful read.
    function badgeReads(read) {
      let running;
      let again = false;
      let closed = false;
      signedOutHandlers.add(() => { closed = true; });
      return () => {
        if (closed) return Promise.resolve({ ok: false });
        if (running) { again = true; return running; }
        running = (async () => {
          try {
            let answer;
            do {
              again = false;
              answer = await read(() => !closed);
            } while (again && !closed);
            return closed ? { ok: false } : answer;
          } finally {
            running = null;
          }
        })();
        return running;
      };
    }
    const refreshUnread = badgeReads(async current => {
      const answer = await captureApi('/api/notifications/unread-count', { fresh: true });
      if (answer.ok && current()) drawUnread(numeric(answer.value?.count ?? answer.value?.unreadCount ?? answer.value));
      return answer;
    });
    let popover;
    let updatingList = false;
    let shownGlobe, shownChoices;

    function drawColonies() {
      const switcher = $('#colony-switcher');
      const planet = colony.current;
      const name = $('[data-name]', switcher);
      const label = planet ? planet.name : t('shell.colony.none');
      if (name.textContent !== label) name.textContent = label;
      const location = $('[data-coordinates]', switcher);
      const at = planet ? coordinates(planet) : '';
      if (location.textContent !== at) location.textContent = at;
      const portrait = globe(planet);
      if (shownGlobe !== portrait) {
        $('.colony-button [data-globe]', switcher).outerHTML = portrait;
        shownGlobe = portrait;
      }
      const choices = $('[data-colonies]', switcher);
      const html = colony.list.map((item) => `<li><button type="button" class="colony-choice" data-colony="${escapeHtml(item.id)}"${item === planet ? ' aria-current="true"' : ''}${worldTip(item)}>${globe(item)}<span class="colony-text"><strong dir="auto">${escapeHtml(item.name)}</strong><small>${coordinates(item)}</small>${energyMark(item)}</span></button></li>`).join('');
      if (shownChoices === html) return;
      const focused = document.activeElement?.dataset?.colony;
      choices.innerHTML = html;
      shownChoices = html;
      if (focused) $$('[data-colony]', choices).find((button) => button.dataset.colony === focused)?.focus();
    }

    /** What there is of a resource now, and how full its storage is. */
    const stockNow = (name) => ({ ...storageState(snapshot.outlook, name), rate: numeric(snapshot.projection.productionPerHour?.[name]) });

    // Only storage changes with the clock. Rates, energy and Dark Matter
    // come from the server and change when we receive a new snapshot.
    function drawResources(fresh = false) {
      if (!snapshot) return;
      STOCKS.forEach((name) => {
        const cell = $(`[data-resource="${name}"]`, bar);
        const stock = storageState(snapshot.outlook, name);
        const { isFull, isNear } = stock;
        let note = null;
        if (fresh || cell.classList.contains('is-full') !== isFull) {
          const rate = numeric(snapshot.projection.productionPerHour?.[name]);
          note = isFull ? t('shell.resource.full') : t('shell.resource.rate', { rate: `${rate < 0 ? '−' : '+'}${formatCompact(Math.abs(rate))}` });
        }
        write(cell, Math.floor(stock.amount), note);
        cell.classList.toggle('is-full', isFull);
        cell.classList.toggle('is-near', isNear);
        const progress = $('progress', cell);
        const percent = Math.min(100, stock.percent);
        if (progress.value !== percent) progress.value = percent;
        drawStore($('[data-store]', cell), stock);
      });
      if (!fresh) return;
      const energy = snapshot.projection.energy || {};
      const energyCell = $('[data-resource="energy"]', bar);
      const short = shortageOf(snapshot.projection);
      const isShort = numeric(energy.net) < 0 && !hardlyShort(snapshot.projection);
      write(energyCell, numeric(energy.net), short ? null : isShort ? t('shell.resource.energy_short') : t('shell.resource.energy_of', { supply: formatCompact(energy.supply) }));
      drawShortage(energyCell, short);
      energyCell.classList.toggle('is-short', isShort);
      if (snapshot.darkMatter !== null) write($('[data-resource="darkMatter"]', bar), snapshot.darkMatter, '');
    }

    /** What missing energy costs, as a link to the ways out. It has the tooltip then, in place of the button. */
    function drawShortage(cell, short) {
      const more = $('.resource-more', cell);
      if (more.hidden !== Boolean(short)) more.hidden = Boolean(short);
      const note = $('[data-rate]', cell);
      const words = short ? t('forecast.short.bar', { percent: 100 - short.percent }) : '';
      if ((note.dataset.short || '') === words) return;
      note.dataset.short = words;
      if (short) note.innerHTML = `<a class="energy-way" href="${ENERGY_PAGE}"${tipLive('resource', 'energy')}>${icon('warning')}<span class="way-words">${escapeHtml(words)}</span><span class="way-short" aria-hidden="true">−${escapeHtml(percentText(100 - short.percent))}</span></a>`;
    }

    /** Beside the amount: how full, a sign from 90 % on, and the time that is left. A phone shows the sign alone. */
    function drawStore(node, stock) {
      // "Storage full" stands beside it then, and loot can fill it many times over.
      const percent = stock.isFull ? '' : percentText(stock.percent);
      const next = Math.min(stock.full, stock.empty);
      // Two units are enough here; the tooltip and the overview have the moment.
      const time = next < Infinity ? waitText(next).split(' ').slice(0, 2).join(' ') : '';
      const words = stock.isFull || stock.isNear ? t(stock.isFull ? 'forecast.full' : 'forecast.near') : '';
      const html = `${words ? `${icon('warning')}<span class="sr-only">${escapeHtml(words)}</span>` : ''}${percent ? `<span>${escapeHtml(percent)}</span>` : ''}${time ? `<span><span class="sr-only">${escapeHtml(t(stock.full < Infinity ? 'forecast.full_after' : 'forecast.empty_after'))} </span>${escapeHtml(time)}</span>` : ''}`;
      if (node.dataset.shown === html) return;
      node.dataset.shown = html;
      node.innerHTML = html;
    }

    const shownAmounts = new WeakMap();
    function write(cell, amount, note) {
      const strong = $('[data-amount]', cell);
      if (shownAmounts.get(strong) !== amount) {
        // Ten digits and more do not fit; the tooltip of the cell has them all.
        strong.classList.toggle('is-long', Math.abs(amount) >= 1e9);
        if (!strong.firstElementChild) strong.innerHTML = '<span class="full-amount"></span><span class="short-amount"></span>';
        const full = formatNumber(amount);
        const compact = formatCompact(amount);
        if (strong.firstElementChild.textContent !== full) strong.firstElementChild.textContent = full;
        if (strong.lastElementChild.textContent !== compact) strong.lastElementChild.textContent = compact;
        shownAmounts.set(strong, amount);
      }
      if (note !== null) {
        const small = $('[data-rate]', cell);
        if (small.textContent !== note) small.textContent = note;
      }
    }

    /** Asks for the current state. Calls that overlap share one answer. */
    function refresh() {
      refreshing ||= load().finally(() => { refreshing = null; });
      return refreshing;
    }

    async function load() {
      // Amounts count on from now, so an old answer would be wrong here.
      const now = { fresh: true };
      refreshUnread();
      try {
        const planets = await api('/api/planets', now);
        // The initial selection emits a synchronous colony event. Wait until
        // the energy outlooks are ready before drawing the selector once.
        updatingList = true;
        try { colony.update(planets); } finally { updatingList = false; }
        learnColonies(planets);
        drawColonies();
        const planet = colony.current;
        if (planet) {
          // The list has the figures of every colony; a gateway before that is asked for one.
          const [projection, darkMatter] = await Promise.all([
            planet.resources ?? api(`/api/planets/${encodeURIComponent(planet.id)}/resources`, now),
            planet.accountDarkMatter ?? captureApi('/api/account/resources', now)
              .then(account => account.ok ? numeric(account.value.darkMatter) : null)
          ]);
          if (!planet.resources) { learnColony(planet, projection); drawColonies(); }
          snapshot = { planet, projection, outlook: outlooks.get(String(planet.id)), darkMatter };
          drawResources(true);
          drawForecasts();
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

    const messageCounts = badgeReads(async current => {
      const answer = await captureApi('/api/messages/unread-count', { fresh: true });
      if (answer.ok && current()) {
        const count = numeric(answer.value.unreadCount);
        for (const link of $$('a.nav-link[href="/messages"]')) {
          let badge = $('.nav-unread', link);
          if (!badge && !count) continue;
          if (!badge) {
            badge = document.createElement('span');
            badge.className = 'nav-unread';
            link.append(badge);
          }
          badge.hidden = count < 1;
          badge.textContent = count > 99 ? '99+' : formatNumber(count);
          const label = document.createElement('span');
          label.className = 'sr-only';
          label.textContent = ' ' + t('social.messages.unread');
          badge.append(label);
        }
      }
      return answer;
    });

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
        updating: () => t('shell.link.updating'),
        offline: () => t('shell.link.offline')
      };
      if (!labels[state]) return;
      button.dataset.state = state;
      $('[data-label]', button).textContent = labels[state]();
      const down = state === 'offline' || (state === 'reconnecting' && failures >= 2);
      if (state === 'live' || state === 'updating') whenReleased(() => notices.drop((id) => id === 'link'));
      else if (down && !$('#notices [data-notice="link"]') && !drawLink.told) {
        // Once per outage; the lamp keeps showing the state.
        drawLink.told = true;
        notify({ tone: 'warn', id: 'link', title: t('shell.link.lost_title'), text: t('shell.link.lost_text'), action: { label: t('shell.link.retry'), run: realtime.retryNow } });
      }
      if (state === 'live') drawLink.told = false;
    }

    // A late identity read must not undo an equip (or unequip) in the shop.
    // Scope each slot independently so changing the fleet keeps the other two.
    const combatSlots = new Map([
      ['fleet_beam', ['fleetBeam', 'fleet']],
      ['defense_beam', ['defenseBeam', 'defense']],
      ['dome_shield', ['domeShield', 'dome']]
    ]);
    const skinSlots = new Map([
      ['ship_skin', ['shipSkin', ['neon-fleet-trail', 'matrix-cruiser', 'matrix-battleship', 'signal-hull']]],
      ['building_skin', ['buildingSkin', ['solar-foundry', 'signal-facade']]],
      ['decoration', ['decoration', ['matrix-decoration', 'signal-beacon']]]
    ]);
    const changedSlots = new Set();
    function setCombatStyle(kind, style) {
      const skin = skinSlots.get(kind);
      if (skin) {
        changedSlots.add(kind);
        const [attribute, codes] = skin;
        if (codes.includes(style)) document.documentElement.dataset[attribute] = style;
        else delete document.documentElement.dataset[attribute];
        return;
      }
      const slot = combatSlots.get(kind);
      if (!slot) return;
      changedSlots.add(kind);
      const [attribute, prefix] = slot;
      const root = document.documentElement.dataset;
      if (style === prefix + '-pink') root[attribute] = 'pink';
      else if (style === prefix + '-green') root[attribute] = 'green';
      else delete root[attribute];
    }

    let avatarRevision = 0;
    function setAvatar(code) {
      avatarRevision++;
      const button = $('button[aria-controls="account-menu"]');
      if (button) button.innerHTML = code ? shopArt(code, 'cosmetic') : icon('account');
    }

    let refreshTimer = 0;

    // Send no idle heartbeat. Socket messages, animation frames, a tab
    // becoming visible and requests for fresh queue state are not input.
    function watchPlayerInput() {
      if (meta('staff-view')) return;
      const events = ['pointerdown', 'keydown', 'wheel', 'click', 'pointermove'];
      let next = 0;
      function input(event) {
        if (!event.isTrusted || event.repeat || document.hidden || signedOut) return;
        if (event.type === 'pointermove' && !event.movementX && !event.movementY) return;
        const now = performance.now();
        if (now < next) return;
        next = now + 30000;
        // Don't invalidate cached gameplay answers or lock the current form.
        ask('/api/users/me/interaction', { method: 'POST', body: '{}' }).catch(() => {});
      }
      for (const name of events) document.addEventListener(name, input, { capture: true, passive: true });
      signedOutHandlers.add(() => {
        for (const name of events) document.removeEventListener(name, input, true);
      });
    }

    // Coalesce only snapshot reads. Chat, alerts and other realtime listeners
    // still receive every event immediately. A continuous stream cannot keep
    // pushing the timer back, and a read started before the news cannot cover it.
    function watchShellNews(syncMail) {
      let timer = 0;
      let mail = false;
      let unread = false;
      let dirty = false;
      let waiting = false;
      let stopped = false;
      const flush = async () => {
        timer = 0;
        if (mail) { mail = false; syncMail(); }
        // A read receipt changes the bell alone. A full snapshot also
        // refreshes the bell, so a mixed batch needs no separate request.
        if (unread && !dirty) { unread = false; refreshUnread(); }
        if (waiting || !dirty) return;
        if (refreshing) {
          waiting = true;
          try { await refreshing; } finally { waiting = false; }
        }
        if (stopped) return;
        dirty = unread = false;
        refresh();
      };
      const unsubscribe = realtime.on(event => {
        if (event.type !== 'resync' && event.data?.eventType === 'notification.read') unread = true;
        else dirty = true;
        if (event.type === 'resync' || event.data?.eventType?.startsWith('message.')) mail = true;
        if (!timer) timer = window.setTimeout(flush, 150);
      });
      signedOutHandlers.add(() => {
        stopped = true;
        window.clearTimeout(timer);
        unsubscribe();
      });
    }

    // Move the existing controls so the live clock, forms and listeners stay intact.
    function mobileDeck() {
      if (!window.matchMedia) return;
      const menu = $('#menu-dialog');
      const bottom = $('.player-bottom');
      if (!menu || !bottom) return;
      const footer = $('.site-footer', bottom);
      const phone = window.matchMedia('screen and (max-width: 47.9rem)');
      let compact = false;
      function onScroll() {
        const next = phone.matches && window.scrollY > (compact ? 8 : 64);
        if (next === compact) return;
        compact = next;
        // Reserve the released space in flow so shrinking the sticky bar
        // cannot move the reading position or toggle it back on short pages.
        const deck = bar.parentElement;
        const height = deck.getBoundingClientRect().height;
        bar.classList.toggle('is-compact', compact);
        if (compact) deck.style.setProperty('margin-block-end', Math.max(0, height - deck.getBoundingClientRect().height) + 'px');
        else deck.style.removeProperty('margin-block-end');
      }
      function layout() {
        if (phone.matches) {
          if (footer) menu.querySelector('.dialog-heading').after(footer);
          window.addEventListener('scroll', onScroll, { passive: true });
        } else {
          if (footer && menu.contains(footer)) bottom.prepend(footer);
          window.removeEventListener('scroll', onScroll);
        }
        onScroll();
      }
      phone.addEventListener('change', layout);
      layout();
    }

    function start() {
      bar = $('#resource-bar');
      $$('[data-popover]').forEach((button) => wirePopover(button));
      $('#menu-button')?.addEventListener('click', () => openDialog($('#menu-dialog')));
      $('#logout-button')?.addEventListener('click', logOut);
      if (!bar) return;
      mobileDeck();
      watchPlayerInput();
      // answers.read shares the preloaded or in-flight identity with the
      // current page. This is intentionally outside resource refresh().
      const revision = avatarRevision;
      captureApi('/api/users/me').then(answer => {
        if (answer.ok && typeof quickStart !== 'undefined') quickStart.configure(answer.value?.quickStart);
        if (answer.ok && answer.value?.avatar && revision === avatarRevision) setAvatar(answer.value.avatar);
        if (answer.ok && answer.value) {
          if (typeof deviceSecurity !== 'undefined') deviceSecurity.start(answer.value);
          if (typeof siteContent !== 'undefined') siteContent.scope(answer.value.universeId);
          for (const [kind, style] of Object.entries({ ...answer.value.combatStyles, ...answer.value.visualStyles })) {
            if (!changedSlots.has(kind)) setCombatStyle(kind, style);
          }
        }
      });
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
      $('#colony-switcher').addEventListener('error', event => {
        if (event.target.matches?.('img')) shownGlobe = shownChoices = undefined;
      }, true);
      document.addEventListener('universus:colony', () => {
        if (updatingList) return;
        drawColonies();
        refresh();
      });
      realtime.onState(drawLink);
      $('#link-state').addEventListener('click', realtime.retryNow);
      if (typeof watchAnnouncements === 'function' && !meta('staff-view')) watchAnnouncements();
      const hasMail = !meta('staff-view') && $$('a.nav-link[href="/messages"]').length;
      const syncMail = () => {
        if (hasMail && !$('#content [data-view="messages"]')) messageCounts();
      };
      syncMail();
      watchShellNews(syncMail);
      window.setInterval(drawResources, 1000);
      refreshTimer = window.setInterval(() => {
        if (document.visibilityState === 'visible') { refresh(); syncMail(); }
      }, REFRESH_EVERY);
      signedOutHandlers.add(() => window.clearInterval(refreshTimer));
      refresh();
      // A look by staff gets no live events; it reads what the API shows.
      if (!meta('staff-view')) realtime.start();
    }

    registerTip('resource', (name) => snapshot && resourceCard(name, {
      projection: snapshot.projection, darkMatter: snapshot.darkMatter, isStale: bar.classList.contains('is-stale'),
      stock: ['energy', 'darkMatter'].includes(name) ? null : stockNow(name)
    }));

    return { start, refresh, refreshUnread, setAvatar, setCombatStyle, messageCounts };
  })();

