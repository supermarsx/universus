  // --- Start ----------------------------------------------------------------

  /** The end of the player's session, from the cookie that a new login in any tab replaces. */
  const sessionEnd = () => numeric(/(?:^|; )universus_session_ends=(\d+)/.exec(document.cookie)?.[1]) * 1000;
  const logInAgain = () => {
    const here = `${window.location.pathname}${window.location.search}`;
    // In a new tab, so that nothing on this page is lost.
    window.open(`/login?next=${encodeURIComponent(here)}`, '_blank', 'noopener');
  };

  /** What the server put into the document, once. */
  function takeFirstAnswers() {
    const kept = $('#first-answers');
    if (!kept) return;
    try { answers.fromDocument(JSON.parse(kept.content.textContent)); } catch (error) { console.error(error); }
    kept.remove();
  }

  /** A whole page that was refused for too many requests loads by itself, like a part of one (`loadAgain`). */
  function loadPageAgain() {
    const KEY = 'universus.page-again';
    const node = $('[data-again]');
    try {
      const storage = window.sessionStorage;
      if (!node) return storage.removeItem(KEY);
      const tries = numeric(storage.getItem(KEY)) + 1;
      const wait = numeric(node.dataset.again) + Math.random() * AGAIN_SPREAD;
      // Without a place to count there would be no end to it.
      storage.setItem(KEY, String(tries));
      if (tries > AGAIN_TRIES || wait > AGAIN_LONGEST) return undefined;
      node.textContent = t('shell.view.again', { wait: formatDuration(Math.ceil(wait)) });
      window.setTimeout(() => window.location.reload(), wait * 1000);
    } catch (_) { /* private mode */ }
    return undefined;
  }

  function start() {
    loadPageAgain();
    startServerClock();
    notices.start();
    takeFirstAnswers();
    wireAuthentication();
    siteContent.start();
    shell.start();
    if ($('#resource-bar')) startForecasts();
    // The short script of the pages without a session has none.
    if ($('.page-head')) pageHead.start();
    if (document.body.classList.contains('app') && !meta('staff-view')) {
      watchSession(sessionEnd, { label: t('shell.session.again'), run: logInAgain });
      watchPlayer();
    }
    if ($('#resource-bar')) startOnPage.forEach((run) => run());
    incidentNotice.start();
    if (meta('service-worker')) installed.start();
    languageSync.watch();
    // Staff look at the game in their own language.
    if ($('#resource-bar') && !meta('staff-view')) languageSync.start();
    followNews();
    startView();
    // Last: it waits until the view has its contents.
    languageChange.start();
    // Only pages without a session have it.
    if (typeof startSky === 'function') startSky();
  }

  start();
})();
