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

  startOnPage.push(() => {
    noticeAlerts.start();
    visits.start();
    floatingChat.start();
  });
