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

  function start() {
    startServerClock();
    notices.start();
    takeFirstAnswers();
    wireAuthentication();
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
  }

  start();
})();
