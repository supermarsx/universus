  // --- Views of the game ------------------------------------------------------

  // Views that have not moved to `registerView` in their own files yet.
  const LIVE = { live: true };
  registerView('overview', loadOverview, { live: true, refresh: refreshOverview, notices: true });
  registerView('buildings', loadBuildings, LIVE);
  registerView('research', loadResearch, LIVE);
  registerView('shipyard', loadShipyard, LIVE);
  registerView('defences', loadDefences, LIVE);
  registerView('fleet', loadFleet, { live: true, refresh: refreshFleet, notices: true });
  registerView('galaxy', loadGalaxy, { live: true, refresh: () => {} });
  registerView('moons', loadMoons, LIVE);
  registerView('missiles', loadMissiles, LIVE);
  registerView('reports', loadReports, { live: true, refresh: refreshReports });
  registerView('vacation', loadVacation, LIVE);
  registerView('simulator', root => loadSimulator(root, simulatorPlanners), { live: true, refresh: () => {} });
  registerView('leaderboard', loadLeaderboard);
  registerView('lobby', loadLobby);
  registerView('player', loadPlayer);
  registerView('achievements', loadAchievements, LIVE);
  registerView('messages', loadMessages);
  registerView('chat', loadChat);
  registerView('marketplace', loadMarketplace, LIVE);
  // An open order looks after itself.
  registerView('shop', loadShop, { live: true, refresh: () => { if (!query().get('order')) reloadView(); } });
  registerView('matrix-shop', loadMatrixShop, LIVE);
  registerView('notifications', loadNotifications);
  registerView('announcements', loadAnnouncements);
  registerView('support', loadSupport);
  registerView('funding', funding.load);
  registerView('alliance', loadAlliance, LIVE);
  registerView('alliance-find', loadAllianceSearch, LIVE);
  registerView('alliance-treasury', loadTreasury, LIVE);
  registerView('alliance-depot', loadDepot, LIVE);
  registerView('alliance-wars', loadWars, LIVE);
  registerView('alliance-diplomacy', loadDiplomacy, LIVE);
  registerView('alliance-manage', loadManage, LIVE);
  registerView('account', loadAccount);
  registerView('privacy', loadPrivacy);

  // Only game view names, never URLs, search terms or player identifiers.
  // The server checks the current account preference before incrementing.
  startView.countPage = (page) => {
    if (meta('staff-view') || ['account', 'privacy', 'player', 'support', 'funding'].includes(page) || startView.countsDisabled) return;
    // Counting a visit must not clear the game cache or hold a submitted form.
    ask('/api/analytics/events', { method: 'POST', referrerPolicy: 'no-referrer', body: jsonBody({
      aggregateOnly: true, eventType: 'page_view', properties: { page }
    }) }).catch(() => {});
  };

  // A single history entry keeps Back one step away from the unchanged game.
  const helpPath = path => /^\/help(?:\/[a-z0-9_-]+)?$/.test(path);
  function openHelp(address, returning = false) {
    const dialog = document.createElement('dialog');
    dialog.className = 'game-reader help-reader';
    dialog.setAttribute('aria-labelledby', 'help-reader-title');
    dialog.innerHTML = `<div class="dialog-heading"><h2 id="help-reader-title">${escapeHtml(t('page.help'))}</h2>
      <button class="tool" type="button" aria-label="${escapeHtml(t('shell.close'))}" data-close autofocus>${icon('close')}</button></div>
      <div class="reader-text" tabindex="0"></div>`;
    const content = $('.reader-text', dialog);
    const original = location.href;
    let current, chapter;
    document.body.append(dialog);
    openDialog(dialog);
    if (!returning) history.pushState({ helpReader: address }, '', original);
    dialog.addEventListener('close', () => {
      chapter?.abort();
      dialog.remove();
      if (history.state?.helpReader && location.href === original) history.back();
    }, { once: true });

    function scrollToSection(url) {
      content.scrollTop = 0;
      if (!url.hash) return;
      let id;
      try { id = decodeURIComponent(url.hash.slice(1)); } catch { return; }
      const section = content.querySelector('#' + CSS.escape(id));
      if (section) content.scrollTop += section.getBoundingClientRect().top - content.getBoundingClientRect().top;
    }

    async function read(url) {
      chapter?.abort();
      chapter = new AbortController();
      const { signal } = chapter;
      current = url;
      loading(content, t('gameplay.loading'));
      try {
        const reply = await fetch(url.pathname + url.search, { signal, redirect: 'error' });
        if (!reply.ok) throw requestError(reply.status);
        const html = await reply.text();
        if (signal.aborted || !dialog.open) return;
        const guide = new DOMParser().parseFromString(html, 'text/html').querySelector('#content [data-guide]');
        if (!guide) throw requestError(502);
        guide.querySelectorAll('script').forEach(script => script.remove());
        guide.dataset.address = url.href;
        content.replaceChildren(guide);
        mountGuide(guide, content, signal);
        finish(content);
        content.focus({ preventScroll: true });
        scrollToSection(url);
      } catch (error) {
        if (!signal.aborted && dialog.open) failure(content, error, () => read(url));
      }
    }

    dialog.addEventListener('click', event => {
      const link = event.target.closest?.('a[href]');
      if (!link || event.defaultPrevented || event.button || event.metaKey || event.ctrlKey ||
          event.shiftKey || event.altKey || link.target || link.hasAttribute('download')) return;
      const url = new URL(link.getAttribute('href'), current);
      if (url.origin !== location.origin || !helpPath(url.pathname)) return;
      event.preventDefault();
      history.replaceState({ helpReader: url.href }, '', original);
      if (url.pathname === current.pathname && url.search === current.search) scrollToSection(url);
      else read(url);
    });
    read(new URL(address));
  }

  function helpHistory(event) {
    const active = $('dialog.help-reader[open]');
    const address = event.state?.helpReader;
    if (!address) return active?.close();
    const url = new URL(address, location.href);
    if (!active && url.origin === location.origin && helpPath(url.pathname)) openHelp(url.href, true);
  }

  // Keep the active game and unfinished forms in place while reading.
  function gameReader(event) {
    const link = event.target.closest?.('a[href]');
    if (!link || link.origin !== location.origin || event.defaultPrevented || event.button ||
        event.ctrlKey || event.metaKey || event.shiftKey || event.altKey || link.hasAttribute('download')) return;
    const path = link.pathname;
    if (helpPath(path) && (!link.target || link.target === '_self')) {
      event.preventDefault();
      return openHelp(link.href);
    }
    const title = new Map([['/terms', 'shell.terms'], ['/privacy-policy', 'shell.privacy'],
      ['/returns', 'page.returns'], ['/impressum', 'page.impressum'], ['/status', 'public.status.link']]).get(path);
    if (!title) return;
    event.preventDefault();
    const menu = link.closest('.footer-legal');
    if (menu) { menu.open = false; menu.querySelector('summary').focus(); }
    const dialog = document.createElement('dialog');
    dialog.className = 'game-reader';
    dialog.setAttribute('aria-labelledby', 'reader-title');
    dialog.innerHTML = `<div class="dialog-heading"><h2 id="reader-title">${escapeHtml(t(title))}</h2><button class="tool" type="button" aria-label="${escapeHtml(t('shell.close'))}" data-close autofocus>${icon('close')}</button></div><div class="reader-text" tabindex="0"></div>`;
    const content = $('.reader-text', dialog);
    document.body.append(dialog);
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    openDialog(dialog);
    if (path === '/status') return loadStatus(content);
    async function read() {
      loading(content, t('gameplay.loading'));
      try {
        const reply = await fetch(path + '?reader=1', { cache: 'no-store', redirect: 'error' });
        if (!reply.ok) throw requestError(reply.status);
        const body = await reply.text();
        if (!dialog.open) return;
        // Only the escaped HTML fragment from our own legal route is accepted.
        if (!/^\s*<(?:p|div|dl)\b/i.test(body)) throw requestError(503);
        content.innerHTML = body;
        finish(content);
      } catch (error) { if (dialog.open) failure(content, error, read); }
    }
    read();
  }

  startOnPage.push(() => {
    document.addEventListener('click', gameReader);
    window.addEventListener('popstate', helpHistory);
    wireNoticePreview();
    noticeAlerts.start();
    visits.start();
    floatingChat.start();
    keyboardNavigation.start();
  });
