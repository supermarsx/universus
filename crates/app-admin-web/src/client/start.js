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

  function start() {
    $$('[data-popover]').forEach((button) => wirePopover(button));
    $('#menu-button')?.addEventListener('click', () => openDialog($('#menu-dialog')));
    $$('[data-sign-out]').forEach((button) => button.addEventListener('click', () => withButtonLock(button, signOut)));
    const lockButton = $('#lock-button');
    lockButton?.addEventListener('click', () => withButtonLock(lockButton, lock));
    $('[data-reload]')?.addEventListener('click', () => window.location.reload());
    wireSteps();
    const root = $('[data-view]');
    const view = root && views.get(root.dataset.view);
    if (!view) return;
    page = { root, load: view.load, original: root.cloneNode(true) };
    view.load(root);
  }

  start();
})();
