  // --- Start ----------------------------------------------------------------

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

  let page = null;

  /**
   * Loads a view that is not `live` from its original HTML, which leaves no
   * handler of the first attempt behind. Returns false for `live` views.
   */
  function restartView(target) {
    const root = target.closest('[data-view]');
    if (!page || root !== page.root || page.view.live) return false;
    const fresh = page.original.cloneNode(true);
    root.replaceWith(fresh);
    page.root = fresh;
    page.view.load(fresh);
    $('#content').focus({ preventScroll: true });
    return true;
  }

  /** Loads a live view again, unless the player is filling in a form in it. */
  function reloadView() {
    if (!page?.view.live) return;
    if (page.edited) {
      notify({ id: 'stale', text: t('shell.view.changed'), action: { label: t('shell.view.refresh'), run: () => { page.edited = false; reloadView(); } } });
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
    const [topic] = (event.data?.eventType || '').split('.');
    if (['message', 'chat'].includes(topic) || (topic === 'notification' && !page.view.notices)) return;
    window.clearTimeout(refreshSoon);
    refreshSoon = window.setTimeout(refreshPage, 300);
  }

  function startView() {
    const root = $('[data-view]');
    const view = root && views.get(root.dataset.view);
    if (!view) return;
    page = { root, view, original: root.cloneNode(true), edited: false };
    root.addEventListener('input', (event) => { if (event.target.name !== 'planetId') page.edited = true; });
    // A form that is not accepted keeps what is in it.
    let sent = false;
    root.addEventListener('submit', () => { sent = page.edited; page.edited = false; }, { capture: true });
    root.addEventListener('universus:refused', () => { page.edited ||= sent; });
    if (view.live) {
      const chosen = colony.remembered();
      if (chosen) root.dataset.selectedPlanet = chosen;
      document.addEventListener('universus:colony', (event) => {
        const id = String(event.detail.id);
        if (root.dataset.selectedPlanet === id) return;
        const first = root.dataset.selectedPlanet === undefined;
        root.dataset.selectedPlanet = id;
        page.edited = false;
        // Without a choice the view took the first colony, as the shell did.
        if (!first) view.load(root);
      });
      realtime.on(onNews);
    }
    view.load(root);
  }

  /** The end of the player's session, from the cookie that a new login in any tab replaces. */
  const sessionEnd = () => numeric(/(?:^|; )universus_session_ends=(\d+)/.exec(document.cookie)?.[1]) * 1000;
  const logInAgain = () => {
    const here = `${window.location.pathname}${window.location.search}`;
    // In a new tab, so that nothing on this page is lost.
    window.open(`/login?next=${encodeURIComponent(here)}`, '_blank', 'noopener');
  };

  function start() {
    startServerClock();
    wireAuthentication();
    shell.start();
    if ($('#resource-bar')) startForecasts();
    if (document.body.classList.contains('app') && !meta('staff-view')) {
      watchSession(sessionEnd, { label: t('shell.session.again'), run: logInAgain });
    }
    if ($('#resource-bar')) noticeAlerts.start();
    incidentNotice.start();
    languageSync.watch();
    // Staff look at the game in their own language.
    if ($('#resource-bar') && !meta('staff-view')) languageSync.start();
    startView();
    // Last: it waits until the view has its contents.
    languageChange.start();
  }

  start();
})();
