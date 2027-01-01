  // --- The page on the screen --------------------------------------------------

  // One read checks for recovery on behalf of the entire player page. All
  // other failed reads resume afterwards. No write enters this retry loop.
  const playerUpdates = (() => {
    let outage = null, serial = 0;
    function accepts(path, error) {
      return !signedOut && document.body.classList.contains('app') &&
        !/^\/api\/(?:status|auth)(?:[/?]|$)/.test(path) &&
        (error.status === 502 || error.status === 503) &&
        (error.updating || error.code === 'universe_maintenance' ||
          ['gateway_unavailable', 'temporarily_unavailable', 'database_unavailable', 'service_unavailable', 'request_failed', 'unavailable'].includes(error.code) ||
          error.outage && error.code !== 'attack_due');
    }
    function finish(job) {
      if (outage !== job) return;
      outage = null;
      window.clearTimeout(job.timer);
      job.dismiss?.();
      job.resume();
    }
    signedOutHandlers.add(() => { if (outage) finish(outage); });
    function begin(error) {
      let resume;
      const done = new Promise(resolve => { resume = resolve; });
      const job = outage = { done, resume, delay: 3000 };
      serial++;
      const announcement = error.code === 'universe_maintenance' ? localText(error.answer?.notice) : '';
      const title = error.updating || error.code === 'universe_maintenance'
        ? t('shell.update.title') : t('shell.update.interrupted');
      job.dismiss = notify({ id: 'system-update', tone: 'warn', title,
        text: [announcement, t('shell.update.retry')].filter(Boolean).join(' ') });
      return job;
    }
    function check(job, error, probe) {
      const wait = Math.max(job.delay, error.retryAfter * 1000 || 0);
      job.delay = Math.min(30000, job.delay * 2);
      job.timer = window.setTimeout(async () => {
        if (job !== outage || signedOut) return;
        try {
          const value = await probe();
          job.result = { value };
        } catch (reason) {
          if (job !== outage) return;
          if (!signedOut && (accepts(job.path, reason) || reason.status === 0 || reason.status === 504)) {
            return check(job, reason, probe);
          }
          job.result = { reason };
        }
        finish(job);
      }, Math.min(wait, 2147483647));
    }
    async function read(path, run) {
      for (;;) {
        try { return await run(); }
        catch (error) {
          if (!accepts(path, error)) throw error;
          if (outage) {
            await outage.done;
            if (signedOut) throw error;
            continue;
          }
          const job = begin(error);
          job.path = path;
          check(job, error, run);
          await job.done;
          if (!job.result || signedOut) throw error;
          if (job.result.reason) throw job.result.reason;
          return job.result.value;
        }
      }
    }
    function refused(path, error) {
      if (!accepts(path, error)) return;
      error.message = t('shell.update.unconfirmed');
      if (outage) return;
      const job = begin(error);
      job.path = '/api/planets';
      check(job, error, () => ask(job.path, { cache: 'no-store' }));
    }
    return { read, refused, get active() { return Boolean(outage); }, get serial() { return serial; } };
  })();

  /** The view that is shown: its element, how it is loaded, and whether what it shows is old. */
  let page = null;
  /** What has to stop when the page is left. */
  const leaving = new Set();

  /**
   * Calls `stop` once when the page of `root` is left, for another page or for
   * good. Drawing the same page again does not call it.
   */
  function whenLeft(root, stop) {
    if (!root.isConnected) return stop();
    leaving.add(stop);
  }

  function stopPage() {
    const stops = [...leaving];
    leaving.clear();
    stops.forEach((stop) => { try { stop(); } catch (error) { console.error(error); } });
  }

  // Only game boards can survive navigation, in this signed-in document.
  // Never serialize form entries, payment pages or account data to storage.
  const viewMemory = (() => {
    const boards = new Set(['overview', 'buildings', 'research', 'shipyard', 'defences',
      'fleet', 'galaxy', 'moons', 'missiles', 'leaderboard', 'achievements', 'matrix-shop']);
    const saved = new Map();
    const key = root => JSON.stringify([root.dataset.view, location.pathname, location.search, root.dataset.selectedPlanet || '']);
    const allowed = root => page?.root === root && !signedOut && !meta('staff-view') &&
      boards.has(root.dataset.view) &&
      !root.querySelector('input[type="password"], input[autocomplete="one-time-code"]');
    signedOutHandlers.add(() => {
      saved.clear();
      if (page?.isOutdated) {
        showAge(page, 0);
        page.root.replaceChildren();
      }
    });

    function leavingView() {
      if (!page) return;
      clearTimeout(page.retryTimer);
      const { root, lastBoard } = page;
      if (!lastBoard || !allowed(root) || page.edited ||
          root.dataset.loaded !== 'true' || page.isOutdated || root.querySelectorAll('*').length > 4500) return;
      saved.delete(lastBoard.key);
      saved.set(lastBoard.key, { at: lastBoard.at, copy: root.cloneNode(true) });
      if (saved.size > 6) saved.delete(saved.keys().next().value);
    }

    function finished(root) {
      if (!allowed(root)) return;
      page.lastBoard = { key: key(root), at: performance.now() };
      page.failedRefresh = false;
      if (!page.renewing && page.retryTimer) showAge(page, 0);
    }

    function failed(root, error) {
      if (page?.root !== root) return false;
      if ([401, 403, 410].includes(error?.status) || error?.code === 'read_only_view') {
        saved.clear();
        answers.clear();
        page.lastBoard = null;
        page.failedRefresh = false;
        showAge(page, 0);
        return false;
      }
      if (!allowed(root)) return false;
      const id = key(root);
      if (![0, 502, 503, 504].includes(error?.status)) {
        saved.delete(id);
        page.lastBoard = null;
        page.failedRefresh = false;
        showAge(page, 0);
        return false;
      }
      const current = page.lastBoard?.key === id && root.dataset.loaded === 'true';
      const last = current ? page.lastBoard : saved.get(id);
      if (!last || (!current && performance.now() - last.at > 1800000)) return false;
      if (!current) {
        const copy = last.copy.cloneNode(true);
        root.replaceChildren(...copy.childNodes);
        root.dataset.loaded = 'true';
        page.lastBoard = { key: id, at: last.at };
      }
      delete root._focus;
      page.failedRefresh = true;
      showAge(page, Math.max(1, performance.now() - last.at));
      return true;
    }
    return { finished, failed, leavingView };
  })();

  function leavePage() {
    viewMemory.leavingView();
    tips.close();
    pagesLeft += 1;
    stopPage();
    page = null;
  }
  signedOutHandlers.add(leavePage);

  /** The view from its original HTML, without any handler of the one before. */
  function freshRoot(target) {
    const fresh = target.original.cloneNode(true);
    target.root.replaceWith(fresh);
    target.root = fresh;
    watchRoot(target);
  }

  function watchRoot(target) {
    const { root } = target;
    target.touched = false;
    ['pointerdown', 'keydown', 'input'].forEach((type) => root.addEventListener(type, () => { target.touched = true; }, { capture: true, passive: true }));
    root.addEventListener('input', (event) => { if (event.target.name !== 'planetId') target.edited = true; });
    // A form that is not accepted keeps what is in it.
    let sent = false;
    root.addEventListener('submit', () => { sent = target.edited; target.edited = false; }, { capture: true });
    root.addEventListener('universus:refused', () => { target.edited ||= sent; });
  }

  /**
   * Draws a view, from kept answers where there are any (UIX-018). Those are
   * asked for again at the same time. `trusted` were asked for just now.
   */
  function showView(target, trusted = []) {
    if (sessionChanged()) return startAgain();
    const pass = answers.begin(trusted);
    target.pass = pass;
    let drawn;
    try { drawn = Promise.resolve(target.view.load(target.root)); }
    catch (error) { drawn = Promise.reject(error); }
    const settled = drawn.catch((error) => console.error(error)).then(() => answers.end(pass));
    // Until the answers are there, nothing on the page is good enough for an order.
    const renewing = settled.then(() => renewView(target, pass));
    target.renewing = renewing;
    renewing.finally(() => { if (target.renewing === renewing) target.renewing = null; });
    return settled;
  }

  async function renewView(target, pass) {
    if (target !== page || signedOut || target.pass !== pass) return;
    if (!pass.renewals.size) {
      if (!target.failedRefresh) showAge(target, 0);
      return;
    }
    const results = await Promise.all(pass.renewals.values());
    if (target !== page || signedOut || target.pass !== pass) return;
    const refused = results.find(({ error }) => [401, 403, 410].includes(error?.status) || error?.code === 'read_only_view');
    // Do not wait for another request to remove data that is no longer allowed.
    if (refused) return failure(target.root, refused.error, () => showView(target));
    if (target.failedRefresh || target.root.dataset.loaded !== 'true') return;
    if (results.some(({ error }) => error)) return showAge(target, Math.max(1, pass.oldest));
    showAge(target, 0);
    if (!results.some(({ isChanged }) => isChanged)) return undefined;
    const trusted = results.filter(({ error }) => !error).map(({ path }) => path);
    if (target.view.live) {
      // What is typed since goes on in the new form.
      keepTyping(target.root);
      await showView(target, trusted);
      stopTyping(target.root);
    } else if (target.touched) {
      target.isOutdated = true;
      notify({ id: 'stale', text: t('shell.view.newer'), action: { label: t('shell.view.refresh'), run: () => { if (page === target) showAgain(target, []); } } });
    } else await showAgain(target, trusted);
    return undefined;
  }

  function showAgain(target, trusted) {
    target.isOutdated = false;
    freshRoot(target);
    return showView(target, trusted);
  }

  /** Marks a page whose answers could not be renewed. Nothing can be ordered from it. */
  function showAge(target, age) {
    clearTimeout(target.retryTimer);
    target.retryTimer = null;
    target.isOutdated = age > 0;
    if (!age) target.retryDelay = 0;
    $('#content > .old-state')?.remove();
    if (!age) return;
    const note = document.createElement('div');
    note.className = 'callout old-state';
    note.setAttribute('role', 'status');
    note.innerHTML = `<p>${escapeHtml(t('shell.view.old', { time: formatDateTime(serverNow() - age) }))}</p><button type="button" class="secondary compact-button">${escapeHtml(t('shell.view.retry'))}</button>`;
    const retry = () => {
      if (page !== target || signedOut || !target.isOutdated || target.renewing) return;
      clearTimeout(target.retryTimer);
      answers.changed();
      showView(target);
    };
    $('button', note).addEventListener('click', retry);
    target.retryDelay = Math.min(60000, (target.retryDelay || 7500) * 2);
    target.retryTimer = window.setTimeout(retry, target.retryDelay);
    $('#content').prepend(note);
  }
  window.addEventListener('online', () => { if (page?.isOutdated && !page.renewing) { answers.changed(); showView(page); } });

  // An order given while the page still shows kept answers waits for the new
  // ones. It goes on by itself only if what the player saw there is the same.
  const HARMLESS = '[role="tab"], [aria-expanded], [data-close], [data-dismiss], .retry-view, .tip-word, .tip-sign, [data-tip-refused], [data-pause]';

  /** What stands around a control, without what a clock changes. */
  function imprint(control) {
    const card = (control.closest('li, tr, form, .panel, section') || control).cloneNode(true);
    $$('time, .queue-time, progress, .orbit, .order-wait, .storage-line, [data-most]', card).forEach((node) => node.remove());
    return `${control.getAttribute('aria-label') ?? ''}|${control.textContent}|${Boolean(control.disabled)}|${card.textContent}`;
  }

  function holdPress(event) {
    const target = page;
    if (!target || (!target.renewing && !target.isOutdated)) return;
    const control = event.type === 'submit' ? event.target : event.target.closest?.('button, input[type="submit"]');
    if (!control || !target.root.contains(control) || control.matches(HARMLESS)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    if (playerUpdates.active) return;
    if (target.isOutdated) {
      notify({ tone: 'warn', id: 'check', text: t('shell.view.old_refused') });
      return;
    }
    if (target.isHolding) return;
    const { selector, index } = describeFocus(target.root, control);
    const seen = imprint(control);
    const beforeUpdate = playerUpdates.serial;
    target.isHolding = true;
    const waited = async () => {
      while (page === target && target.renewing) await target.renewing;
      target.isHolding = false;
      if (page !== target || signedOut) return;
      const now = $$(selector, target.root)[index];
      if (target.isOutdated || beforeUpdate !== playerUpdates.serial || !now || imprint(now) !== seen) {
        notify({ tone: 'warn', id: 'check', text: t(target.isOutdated ? 'shell.view.old_refused' : 'shell.view.check_again') });
        now?.focus?.({ preventScroll: true });
      } else if (event.type === 'submit') now.requestSubmit();
      else now.click();
    };
    waited();
  }
  // Before every other listener.
  ['click', 'submit'].forEach((type) => window.addEventListener(type, holdPress, true));

  /**
   * Loads a view that is not `live` from its original HTML, which leaves no
   * handler of the first attempt behind. Returns false for `live` views. One that
   * nobody `asked` for takes no form away that is being filled in, and moves the
   * focus only if it was in what goes.
   */
  function restartView(target, asked = true) {
    const root = target.closest('[data-view]');
    if (!page || root !== page.root || page.view.live) return false;
    if (!asked && page.edited) {
      $('.error-state > span', target).textContent = t('shell.error.too_many');
      return true;
    }
    const isInside = root.contains(document.activeElement);
    freshRoot(page);
    page.view.load(page.root);
    if (asked || isInside) $('#content').focus({ preventScroll: true });
    return true;
  }

  /** Loads a live view again, unless the player is filling in a form in it. */
  function reloadView() {
    if (!page?.view.live) return;
    if (page.edited) {
      notify({ id: 'stale', text: t('shell.view.changed'), action: { label: t('shell.view.refresh'), run: () => { if (page) page.edited = false; reloadView(); } } });
      return;
    }
    page.view.load(page.root);
  }

  /** After an event or an order: what the view itself updates, or all of it. */
  function refreshPage() {
    if (page?.view.refresh) page.view.refresh(page.root);
    else reloadView();
  }

  /** News about messages changes nothing on a game page, but a notice can tell of an attack. Several events at once are one reload. */
  let refreshSoon = 0;
  function onNews(event) {
    answers.changed();
    if (!page?.view.live) return;
    const [topic] = (event.data?.eventType || '').split('.');
    if (['message', 'chat'].includes(topic) || (topic === 'notification' && !page.view.notices)) return;
    // Keep a steady cadence even when changes arrive more often than the
    // refresh delay. Do not refresh a different page after a navigation.
    if (refreshSoon) return;
    const target = page;
    refreshSoon = window.setTimeout(() => {
      refreshSoon = 0;
      if (page === target && target.root.isConnected) refreshPage();
    }, 300);
  }

  /** Shows the view that is in the document now. */
  function startView() {
    const root = $('[data-view]');
    const view = root && views.get(root.dataset.view);
    if (!view) return Promise.resolve();
    if (typeof siteContent !== 'undefined') siteContent.visit(root.dataset.view);
    if (typeof funding !== 'undefined' && !meta('staff-view')) funding.visit(root.dataset.view);
    startView.countPage?.(root.dataset.view);
    page = { root, view, original: root.cloneNode(true), edited: false, touched: false, renewing: null, isOutdated: false };
    watchRoot(page);
    if (view.live) {
      const chosen = colony.remembered();
      if (chosen) root.dataset.selectedPlanet = chosen;
    }
    const drawn = showView(page);
    if (root.matches?.('.account-view')) settingsSearch(root, drawn);
    return drawn;
  }

  /** Once for all pages of this document. */
  function followNews() {
    document.addEventListener('universus:colony', (event) => {
      if (!page?.view.live) return;
      const { root } = page;
      const id = String(event.detail.id);
      if (root.dataset.selectedPlanet === id) return;
      const first = root.dataset.selectedPlanet === undefined;
      page.edited = false;
      // Detach the old board so even a late answer cannot paint another colony.
      if (!first) {
        viewMemory.leavingView();
        showAge(page, 0);
        freshRoot(page);
        page.lastBoard = null;
        page.failedRefresh = false;
      }
      page.root.dataset.selectedPlanet = id;
      if (!first) showView(page);
    });
    realtime.on(onNews);
  }

  // --- From page to page without a reload (UIX-017) ---------------------------------

  const visits = (() => {
    /** The pages this document can show, from `page_changes.rs`. Nothing without a session. */
    const known = globalThis.universusPages || {};
    /** This long over a link, the player means it. */
    const INTENT = 65;
    const AHEAD_PER_MINUTE = 12;
    const positions = new Map();
    let shown = '';
    let aheadTimes = [];
    let intent = 0;
    let round = 0;
    let isOn = false;

    const hereNow = () => `${window.location.pathname}${window.location.search}`;

    /** The page of an address, if this document may show it. */
    function pageOf(address) {
      const url = playerPaths.expand(address);
      if (url.origin !== window.location.origin || url.hash || !Object.hasOwn(known, url.pathname)) return null;
      return { url, entry: known[url.pathname] };
    }

    /** Not after another tab signed out or changed the language, nor with scripts older than the server. */
    const canStay = () => isOn && !languageChanged && sameSession() && siteVersion === meta('site-version') && !$('.universe-shut');

    /** The first questions of a page, for the colony in use. */
    function needsOf({ entry, url }) {
      const params = url.searchParams;
      const planet = (params.has('planet') && colony.list.find(item => String(item.id) === params.get('planet'))) || colony.current;
      const values = planet ? { planet: id(planet.id), galaxy: numeric(planet.galaxy), system: numeric(planet.system) } : {};
      // The requested board can differ from the route defaults. Never
      // speculate on arbitrary URLs or pass user input through as a path.
      if (url.pathname === '/galaxy' && entry.needs.includes('/api/galaxy/{galaxy}/{system}')) {
        const target = parsePlace(params.get('at'));
        const galaxy = target?.galaxy || Number(params.get('galaxy'));
        const system = target?.system || Number(params.get('system'));
        if ([galaxy, system].every(n => Number.isSafeInteger(n) && n > 0)) Object.assign(values, { galaxy, system });
      }
      if (url.pathname === '/leaderboard') {
        const board = ['players', 'alliances', 'global'].includes(params.get('board')) ? params.get('board') : 'players';
        const category = SCORE_KINDS.includes(params.get('category')) ? params.get('category') : 'total';
        const page = params.get('page') || '1';
        return entry.needs.filter(path => board !== 'global' || path !== '/api/leaderboard/history?board=players').map(path => {
          if (path === '/api/leaderboard/history?board=players') return '/api/leaderboard/history?board=' + board;
          if (path === '/api/leaderboard/players?category=total&page=1' && /^[1-9]\d{0,8}$/.test(page)) {
            return `/api/leaderboard/${board}?category=${category}&page=${page}`;
          }
          return path;
        });
      }
      return entry.needs.map((path) => path.replace(/\{(\w+)\}/g, (all, name) => values[name] ?? all)).filter((path) => !path.includes('{'));
    }

    function drawShell(url, entry) {
      const before = $('#content').dataset.route;
      document.title = `${entry.title} - ${meta('site-name') || 'Universus'}`;
      [['route-title', entry.view], ['route-path', url.pathname], ['nav-section', entry.section]].forEach(([name, value]) => $(`meta[name="${name}"]`)?.setAttribute('content', value));
      document.body.dataset.page = entry.view;
      $$('.nav-link[href]').forEach((link) => {
        const isCurrent = link.getAttribute('href') === entry.nav;
        link.classList.toggle('active', isCurrent);
        if (isCurrent) link.setAttribute('aria-current', 'page'); else link.removeAttribute('aria-current');
      });
      $('.rail .nav-link.active')?.closest('details')?.setAttribute('open', '');
      $$('dialog[open]').forEach((dialog) => dialog.close());
      $$('[aria-expanded="true"][aria-controls]').forEach((button) => {
        const panel = document.getElementById(button.getAttribute('aria-controls'));
        if (panel?.classList.contains('popover')) { panel.hidden = true; button.setAttribute('aria-expanded', 'false'); }
      });
      // Notices about the page before go; those about the player stay.
      notices.drop((id) => !/^(link|session|restricted|version|attack-.+)$/.test(id));
      if (entry.skin && !$('.own-css-off')) $('.footer-menu').insertAdjacentHTML('beforeend', globalThis.universusOwnOff);
      $$('.site-footer input[name="next"]').forEach((input) => { input.value = url.pathname; });
      const barrier = $('.site-footer a[href^="mailto:"]');
      if (barrier && before) barrier.href = barrier.getAttribute('href').replaceAll(encodeURIComponent(before), encodeURIComponent(url.pathname));
      $('h1').textContent = entry.title;
      $('#page-help').innerHTML = entry.help;
      pageHead.show(entry.head);
      installed.drawBack();
    }

    /** Puts the contents of a page into this document. The address is right already. */
    async function draw(url, entry, position) {
      const mine = ++round;
      if (meta('staff-view')) {
        const view = await captureApi('/api/auth/staff-view', { fresh: true });
        if (mine !== round || signedOut) return;
        if (!view.ok) {
          window.history.replaceState(null, '', shown);
          notify({ id: 'check', tone: 'warn', text: view.error, action: { label: t('shell.view.retry'), run: () => open(url.href) } });
          return;
        }
        if (!view.value?.active) return sessionEnded();
      }
      leavePage();
      shown = hereNow();
      const planet = url.searchParams.get('planet');
      if (planet) colony.set(planet);
      answers.ahead(needsOf({ entry, url }));
      if (!looks.has(entry.skin)) await looks.want(entry.skin);
      if (mine !== round || signedOut) return;
      let drawn;
      await crossfade(() => {
        if (mine !== round || signedOut) return;
        looks.use(entry.skin);
        drawShell(url, entry);
        const content = $('#content');
        content.innerHTML = entry.body;
        content.dataset.route = url.pathname;
        pageAds.show(url.pathname, entry.ads);
        drawn = startView();
        shell.refresh();
        const heading = $('h1');
        heading.tabIndex = -1;
        heading.focus({ preventScroll: true });
        if (!position) window.scrollTo(0, 0);
        return drawn;
      });
      if (!position || mine !== round || signedOut) return;
      const place = holdPlace();
      place.goTo(position);
      // The page may still be too short, and the player may use it meanwhile.
      await drawn;
      if (mine === round && !place.isLeft()) place.goTo(position);
      place.stop();
    }

    const notePosition = () => positions.set(shown, window.scrollY);

    /** Opens an address: in this document if it can show it, else as a new one. */
    function open(address) {
      const found = canStay() && pageOf(address);
      if (!found || pageAds.needsDocument(found.url.pathname)) return window.location.assign(address);
      notePosition();
      const target = playerPaths.clean(`${found.url.pathname}${found.url.search}`);
      window.history[target === hereNow() ? 'replaceState' : 'pushState'](null, '', target);
      return draw(found.url, found.entry, 0);
    }

    function onClick(event) {
      const link = event.target.closest?.('a[href]');
      if (!link || event.defaultPrevented || event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      if ((link.target && link.target !== '_self') || link.hasAttribute('download') || link.getAttribute('href').startsWith('#')) return;
      const found = canStay() && pageOf(link.href);
      if (!found) return;
      event.preventDefault();
      // The active navigation item may omit a filter or selected subtab.
      // Preserve the live form and scroll position on a repeat visit.
      const current = playerPaths.expand();
      if (found.url.pathname === current.pathname &&
          (found.url.search === current.search || (!link.search && link.matches('.nav-link[aria-current="page"]')))) {
        link.closest('dialog[open]')?.close();
        return;
      }
      open(link.href);
    }

    /** Back and forward. */
    function onReturn() {
      // Only the part after `#` changed.
      if (hereNow() === shown) {
        if (meta('staff-view')) ++round;
        return;
      }
      const found = canStay() && pageOf(window.location.href);
      if (!found || pageAds.needsDocument(found.url.pathname)) return leaveSession();
      positions.set(shown, window.scrollY);
      draw(found.url, found.entry, positions.get(hereNow()) ?? 0);
    }

    /** Reads what a page needs while the player is still on the way to its link. */
    function lookAhead(link) {
      const found = canStay() && pageOf(link.href);
      if (meta('staff-view') || !found || navigator.connection?.saveData || found.url.pathname === playerPaths.expand().pathname) return;
      pageHead.preload(found.entry.head);
      const wanted = needsOf(found).filter((path) => !answers.has(path));
      const now = performance.now();
      aheadTimes = aheadTimes.filter((time) => now - time < 60000);
      if (!wanted.length || aheadTimes.length >= AHEAD_PER_MINUTE) return;
      aheadTimes.push(now);
      answers.ahead(wanted);
    }

    function onIntent(event) {
      const link = event.target.closest?.('a[href]');
      window.clearTimeout(intent);
      if (!link) return;
      if (event.type === 'touchstart') lookAhead(link);
      else intent = window.setTimeout(lookAhead, INTENT, link);
    }

    /** The views change the query of their address themselves. */
    const noteAddress = () => { shown = hereNow(); };

    function start() {
      const current = playerPaths.expand();
      const replace = window.history.replaceState.bind(window.history);
      const clean = playerPaths.clean(hereNow() + window.location.hash);
      if (clean !== hereNow() + window.location.hash) replace(window.history.state, '', clean);
      window.history.replaceState = (...values) => {
        if (values[2]) values[2] = playerPaths.clean(values[2]);
        replace(...values);
        noteAddress();
      };
      if (!Object.hasOwn(known, current.pathname) || meta('page-changes') !== 'on') return;
      isOn = true;
      shown = hereNow();
      window.history.scrollRestoration = 'manual';
      document.addEventListener('click', onClick);
      window.addEventListener('popstate', onReturn);
      ['pointerover', 'focusin', 'touchstart'].forEach((type) => document.addEventListener(type, onIntent, { passive: true }));
      looks.start();
      pageAds.noteFirst(current.pathname);
    }

    return { start, open };
  })();
  const openPage = visits.open;

  /** Runs once on pages of the game, see `views.js`. */
  const startOnPage = [];

  /** Whether the session of this document is still the one of the browser. */
  const sameSession = () => !signedOut && (meta('staff-view')
    ? Boolean(meta('view-mark')) && Number(meta('staff-view')) * 1000 > serverNow()
    : pageMark !== '' && cookieMark() === pageMark && sessionEnd() > serverNow());
  /** Another tab chose another language (`language_change.js`): the next page is loaded in it. */
  let languageChanged = false;

  /**
   * UIX-019: nothing of a player stays for whoever comes next. A page that the
   * browser kept as it was (`persisted`) is checked before it is seen again.
   */
  function watchPlayer() {
    const check = () => { if (!signedOut && sessionChanged()) startAgain(); };
    document.addEventListener('visibilitychange', check);
    window.addEventListener('focus', check);
    window.addEventListener('pagehide', () => {
      if (signedOut) document.body.replaceChildren();
      else stopPage();
    });
    window.addEventListener('pageshow', (event) => {
      if (!event.persisted) return;
      if (signedOut || (pageMark && !sameSession())) {
        document.body.hidden = true;
        window.location.reload();
      } else if (page) showView(page);
    });
  }

  /**
   * The sheets of `look.rs`. Both hold the theme; only the one of the game holds
   * the player's own CSS, and it is off on every other page (UIX-012).
   */
  const looks = (() => {
    const nameOf = (skin) => (skin ? 'game' : 'page');
    const sheet = (skin) => $(`link[rel="stylesheet"][href^="/look/${nameOf(skin)}.css"]`);
    const ready = new Map();
    function want(skin) {
      if (!ready.has(skin)) {
        const link = document.createElement('link');
        link.rel = 'stylesheet';
        link.media = 'not all';
        link.href = `/look/${nameOf(skin)}.css`;
        ready.set(skin, new Promise((done) => {
          ['load', 'error'].forEach((type) => link.addEventListener(type, () => { ready.set(skin, null); done(); }, { once: true }));
          window.setTimeout(done, 2000);
        }));
        document.head.append(link);
      }
      return ready.get(skin);
    }
    return {
      has: (skin) => ready.get(skin) === null,
      want,
      use(skin) {
        const on = sheet(skin);
        if (on) on.media = 'all';
        const off = sheet(!skin);
        // With it goes the rule that shows the button against own CSS.
        if (off) off.media = 'not all';
      },
      start() {
        const skin = Boolean(sheet(true));
        ready.set(skin, null);
        const other = () => want(!skin);
        if ('requestIdleCallback' in window) window.requestIdleCallback(other, { timeout: 5000 }); else window.setTimeout(other, 2000);
      }
    };
  })();
