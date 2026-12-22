  const loaders = {
    overview: loadOverview,
    buildings: loadBuildings,
    research: loadResearch,
    shipyard: loadShipyard,
    fleet: loadFleet,
    galaxy: loadGalaxy,
    leaderboard: loadLeaderboard,
    messages: loadMessages,
    shop: loadShop,
    'matrix-shop': loadMatrixShop,
    notifications: loadNotifications,
    alliance: loadAlliance,
    account: loadAccount,
    privacy: loadPrivacy,
  };

  function start() {
    wireAuthentication();
    const view = $('[data-view]');
    if (!view) return;
    const loader = loaders[view.dataset.view];
    if (loader) loader(view);
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start, { once: true });
  else start();
})();
