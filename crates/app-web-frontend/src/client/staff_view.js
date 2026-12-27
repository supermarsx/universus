  // --- Staff look at the game as a player ------------------------------------

  // The view cookie is shared across tabs. Only the tab that exchanged the
  // one-use code should close. Do not retain the code, player or source URL.
  const VIEW_TAB = 'universus.staff-view-tab';
  /** Trades the code after `#` for a look, and goes to the game. */
  async function openStaffView(form) {
    const link = new URLSearchParams(window.location.hash.slice(1));
    const code = link.get('code') || '';
    const universeId = Number(link.get('universe'));
    // It works once, and leaves the address bar at once.
    if (window.location.hash) window.history.replaceState(null, '', window.location.pathname);
    if (!code || !Number.isInteger(universeId) || universeId < 1) return feedback(form, t('shell.staff_view.no_code'), true);
    feedback(form, t('shell.staff_view.opening'));
    let response;
    try {
      response = await fetch('/staff-view/open', { method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json' }, body: jsonBody({ code, universeId }) });
    } catch (_) { return feedback(form, t('shell.error.unreachable'), true); }
    if (response.ok) {
      try { window.sessionStorage.setItem(VIEW_TAB, '1'); } catch (_) { /* manual close */ }
      return window.location.replace('/overview');
    }
    let answer = null;
    try { answer = await response.json(); } catch (_) { /* no JSON: the status says enough */ }
    feedback(form, requestError(response.status, answer?.code, answer?.error).message, true);
  }

  AUTH_FORMS['staff-view'] = openStaffView;

  function closeEndedView(node) {
    try {
      if (window.sessionStorage.getItem(VIEW_TAB) !== '1') return;
      window.sessionStorage.removeItem(VIEW_TAB);
    } catch (_) { return; }
    const fallback = node.textContent;
    node.textContent = t('shell.staff_view.closing');
    const timer = window.setTimeout(() => {
      node.textContent = fallback;
      window.close();
    }, 3000);
    window.addEventListener('pagehide', () => {
      window.clearTimeout(timer);
      node.textContent = fallback;
    }, { once: true });
  }
  $$('[data-view-ended]').forEach(closeEndedView);

  $$('[data-view-ends]').forEach((node) => {
    const ends = Number(node.dataset.viewEnds) * 1000;
    node.textContent = t('shell.staff_view.until', { time: new Intl.DateTimeFormat(language, { timeStyle: 'short' }).format(ends) });
    window.setTimeout(sessionEnded, Math.max(0, ends - serverNow()));
    // Nobody can prolong a look; it is opened again on the admin site.
    watchSession(() => ends);
  });

