  // --- Start -----------------------------------------------------------------

  let page = null;

  /** Loads the whole view again from its original HTML, after a failure. */
  function restartView(target) {
    const root = target.closest('[data-view]');
    if (!page || root !== page.root || root !== target) return false;
    const fresh = page.original.cloneNode(true);
    root.replaceWith(fresh);
    page.root = fresh;
    page.load(fresh);
    $('#content').focus({ preventScroll: true });
    return true;
  }

  /** Saves the language and opens the same page in it. */
  async function chooseLanguage(tag) {
    try {
      const response = await fetch(`${apiPrefix}/language/${tag}`, { method: 'POST', credentials: 'same-origin' });
      if (!response.ok) throw new Error(t('admin.language_failed'));
      languageMenu.tell(tag);
      window.location.reload();
    } catch (_) { notify({ text: t('admin.language_failed'), tone: 'danger' }); }
  }

  function start() {
    notices.start();
    $$('[data-popover]').forEach((button) => wirePopover(button));
    $('#menu-button')?.addEventListener('click', () => openDialog($('#menu-dialog')));
    $$('[data-sign-out]').forEach((button) => button.addEventListener('click', () => withButtonLock(button, signOut)));
    const lockButton = $('#lock-button');
    lockButton?.addEventListener('click', () => withButtonLock(lockButton, lock));
    languageMenu.start({
      choose: (button) => withButtonLock(button, () => chooseLanguage(button.lang)),
      // This site keeps nothing in the browser, so the member of staff says when.
      follow: () => notify({ id: 'language', text: t('shell.language.changed'), action: { label: t('shell.language.reload'), run: () => window.location.reload() } })
    });
    $('[data-reload]')?.addEventListener('click', () => window.location.reload());
    wireSteps();
    if (document.body.classList.contains('app')) watchSession(sessionTimes.end, { label: t('shell.session.continue'), run: continueSession });
    const root = $('[data-view]');
    const view = root && views.get(root.dataset.view);
    if (!view) return;
    page = { root, load: view.load, original: root.cloneNode(true) };
    view.load(root);
  }

  start();
})();
