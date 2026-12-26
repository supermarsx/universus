  // --- Another language without losing the place -------------------------------
  // All texts, formats and the title belong to one language, so a new one is a
  // new load of the same address. The place on the page and what is typed go
  // over that one load in the storage of the tab, and are deleted by the next
  // page whatever it is.

  const languageChange = (() => {
    const KEPT = 'universus.language-change';
    /** A load takes no longer. What is older belongs to a page that never came. */
    const FRESH = 60000;
    /** Pages about the account and about money: nothing typed there is kept. */
    const PRIVATE_PAGES = /^\/(account|shop|matrix-shop)(\/|$)/;
    const PRIVATE_FIELDS = /password|passwort|code|token|secret|invitation|cc-/i;
    const typed = new Set();
    /** The button of the choice that is on its way. */
    let wanted = null;

    const mayKeep = (field) => !PRIVATE_PAGES.test(window.location.pathname)
      && !['password', 'file', 'hidden'].includes(field.type)
      && !PRIVATE_FIELDS.test(`${field.name} ${field.id} ${field.autocomplete}`) && !field.closest('dialog');
    const inUse = () => [...typed].filter((field) => field.isConnected);

    function keep() {
      const page = document.documentElement;
      const kept = {
        path: window.location.pathname,
        // Tells apart two people who log in one after the other.
        mark: meta('session-mark'),
        at: serverNow(),
        top: window.scrollY,
        end: window.scrollY > 0 && page.scrollHeight - page.clientHeight - window.scrollY < 4,
        focus: Boolean(document.activeElement?.closest('.languages')),
        fields: inUse().filter(mayKeep).map((field) => ({ ...describeFocus(document.body, field), value: field.value, checked: Boolean(field.checked) }))
      };
      try { window.sessionStorage.setItem(KEPT, JSON.stringify(kept)); } catch (_) { /* Then the page starts afresh. */ }
    }

    function reload() {
      keep();
      window.location.reload();
    }

    /** The last choice counts, also one made while the one before is on its way. */
    async function choose(button) {
      const isSending = wanted !== null;
      wanted = button;
      if (isSending) return;
      let sent = null;
      try {
        while (sent !== wanted) {
          sent = wanted;
          // The answer leads to a page, which is loaded below and not here.
          const answer = await fetch('/language', { method: 'POST', body: new URLSearchParams({ lang: sent.value }), credentials: 'same-origin', redirect: 'manual' });
          if (answer.type !== 'opaqueredirect' && !answer.ok) throw new Error('refused');
        }
      } catch (_) {
        // The form as it works without scripts, which shows what is wrong.
        const last = wanted;
        wanted = null;
        last.form.dataset.plain = 'true';
        last.click();
        return;
      }
      languageMenu.tell(sent.value);
      reload();
    }

    /** Another window has the new language already. What would be lost here decides the player. */
    function follow(tag) {
      languageSync.choose(tag);
      // Whatever the player decides: the next page is a new document (`visits.js`).
      languageChanged = true;
      const isLost = $('dialog[open]') || inUse().some((field) => !mayKeep(field) && (field.checked || field.value));
      if (!isLost || !$('#notices')) return reload();
      notify({ id: 'language', text: t('shell.language.changed'), action: { label: t('shell.language.reload'), run: reload } });
    }

    /** Runs once every part of the page has its contents, unless the player has begun to use the page. */
    function whenLoaded(run, giveUp) {
      // A view that has not begun yet still has the sign of loading from the server.
      const isBusy = () => $('[aria-busy="true"], [data-view] > .loading-state');
      if (!isBusy()) return run();
      const begun = ['wheel', 'touchmove', 'pointerdown', 'keydown'];
      const stop = () => {
        observer.disconnect();
        window.clearTimeout(timer);
        window.clearTimeout(rest);
        begun.forEach((name) => document.removeEventListener(name, stop, true));
      };
      // A page may load in turns, with a moment of rest between them.
      let rest = 0;
      const observer = new MutationObserver(() => {
        window.clearTimeout(rest);
        if (!isBusy()) rest = window.setTimeout(() => { stop(); run(); }, 120);
      });
      const timer = window.setTimeout(() => { stop(); giveUp(); }, 20000);
      observer.observe(document.body, { subtree: true, childList: true, attributeFilter: ['aria-busy'] });
      begun.forEach((name) => document.addEventListener(name, stop, true));
    }

    /** The lines have their final height once the fonts are there, and what was hidden is drawn a moment later. */
    async function settled() {
      if (document.readyState !== 'complete') await new Promise((done) => { window.addEventListener('load', done, { once: true }); });
      await document.fonts?.ready;
      await new Promise((done) => { window.setTimeout(done, 50); });
    }

    function restore() {
      let kept = null;
      try {
        kept = JSON.parse(window.sessionStorage.getItem(KEPT));
        window.sessionStorage.removeItem(KEPT);
      } catch (_) { /* Nothing to go on with. */ }
      if (!kept || kept.path !== window.location.pathname || kept.mark !== meta('session-mark') || serverNow() - kept.at > FRESH) return;
      const place = holdPlace();
      const goToPlace = () => place.goTo(kept.end ? document.documentElement.scrollHeight : kept.top);
      whenLoaded(async () => {
        kept.fields.forEach(({ selector, index, value, checked }) => {
          const field = $$(selector)[index];
          if (field && mayKeep(field)) fillAgain(field, { value, checked });
        });
        if (place.isLeft(kept.top)) return place.stop();
        goToPlace();
        await settled();
        if (place.isLeft()) return place.stop();
        goToPlace();
        place.stop();
        // Not earlier: the footer is out of sight until the page has its contents.
        if (kept.focus && document.activeElement === document.body) $('.languages summary')?.focus({ preventScroll: true });
      }, place.stop);
    }

    function start() {
      document.addEventListener('input', ({ target }) => {
        if (!target.closest('.languages')) typed.add(target);
      }, true);
      languageMenu.start({ choose, follow });
      restore();
    }

    return { start };
  })();

