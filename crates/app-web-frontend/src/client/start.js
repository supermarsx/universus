  // --- Start ----------------------------------------------------------------

  // Views that have not moved to `registerView` in their own files yet.
  const LIVE = { live: true };
  registerView('overview', loadOverview, LIVE);
  registerView('buildings', loadBuildings, LIVE);
  registerView('research', loadResearch, LIVE);
  registerView('shipyard', loadShipyard, LIVE);
  registerView('fleet', loadFleet, LIVE);
  registerView('galaxy', loadGalaxy);
  registerView('leaderboard', loadLeaderboard);
  registerView('messages', loadMessages);
  registerView('shop', loadShop);
  registerView('matrix-shop', loadMatrixShop);
  registerView('notifications', loadNotifications);
  registerView('alliance', loadAlliance);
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

  function startView() {
    const root = $('[data-view]');
    const view = root && views.get(root.dataset.view);
    if (!view) return;
    page = { root, view, original: root.cloneNode(true), edited: false };
    root.addEventListener('input', (event) => { if (event.target.name !== 'planetId') page.edited = true; });
    root.addEventListener('submit', () => { page.edited = false; });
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
      realtime.on(reloadView);
    }
    view.load(root);
  }

  function start() {
    wireAuthentication();
    shell.start();
    startView();
  }

  start();
})();
