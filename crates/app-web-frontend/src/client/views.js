  // --- Views of the game ------------------------------------------------------

  // Views that have not moved to `registerView` in their own files yet.
  const LIVE = { live: true };
  registerView('overview', loadOverview, { live: true, notices: true });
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
  registerView('simulator', loadSimulator, { live: true, refresh: () => {} });
  registerView('leaderboard', loadLeaderboard);
  registerView('player', loadPlayer);
  registerView('achievements', loadAchievements, LIVE);
  registerView('messages', loadMessages);
  registerView('chat', loadChat);
  registerView('marketplace', loadMarketplace, LIVE);
  // An open order looks after itself.
  registerView('shop', loadShop, { live: true, refresh: () => { if (!query().get('order')) reloadView(); } });
  registerView('matrix-shop', loadMatrixShop, LIVE);
  registerView('notifications', loadNotifications);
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
    if (meta('staff-view') || ['account', 'privacy', 'player'].includes(page) || startView.countsDisabled) return;
    // Counting a visit must not clear the game cache or hold a submitted form.
    ask('/api/analytics/events', { method: 'POST', referrerPolicy: 'no-referrer', body: jsonBody({
      aggregateOnly: true, eventType: 'page_view', properties: { page }
    }) }).catch(() => {});
  };

  // Keep the active game and unfinished forms in place while reading.
  function gameReader(event) {
    const link = event.target.closest?.('a[href]');
    if (!link || link.origin !== location.origin || event.defaultPrevented || event.button ||
        event.ctrlKey || event.metaKey || event.shiftKey || event.altKey || link.hasAttribute('download')) return;
    const path = link.pathname;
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
    noticeAlerts.start();
    visits.start();
    floatingChat.start();
    keyboardNavigation.start();
  });
