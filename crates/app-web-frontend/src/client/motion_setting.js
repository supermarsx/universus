
  // --- Movement (UIX-027) -----------------------------------------------------
  // One answer for everything that moves, as `data-motion` of the document:
  // `full` or `reduced`. Whoever moves something asks here and nobody else:
  //
  //   :root[data-motion="full"] .x { animation: ... }   in a style sheet
  //   moves()                                           in a script
  //   document.addEventListener('motionchange', ...)    it has changed: start or stop
  //
  // The choice of the account is in the sheet that `look.rs` writes. Without a
  // session the one that the device remembers counts. Either goes before what
  // the device asks for; without both the device decides.

  const lessMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  const ofLook = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  /** Staff who look at the pages of a player keep to their own device. */
  const accountMotion = () => (meta('staff-view') ? '' : ofLook('--motion'));
  const moves = () => document.documentElement.dataset.motion === 'full';

  /** Works it out again. Call it after a choice was made. */
  function applyMotion() {
    const account = accountMotion();
    const remembered = { always: 'always', reduced: 'still' }[account] || '';
    // Written only where it is not the same yet: after a choice, or a sign-in on this device.
    if (account && remembered !== motionChoice.get()) {
      if (remembered) motionChoice.set(remembered); else motionChoice.forget();
    }
    const choice = account ? remembered : motionChoice.get();
    const next = choice === 'always' || (!choice && !lessMotion.matches) ? 'full' : 'reduced';
    const root = document.documentElement;
    if (root.dataset.motion === next) return;
    root.dataset.motion = next;
    document.dispatchEvent(new CustomEvent('motionchange'));
  }

  /** The device has animations switched off, and the player was not asked about it yet. */
  const asksMotion = () => accountMotion() === 'auto' && ofLook('--motion-ask') === '1' && lessMotion.matches;

  lessMotion.addEventListener('change', applyMotion);
  document.addEventListener('lookchange', applyMotion);
  applyMotion();
