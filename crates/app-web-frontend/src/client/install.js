  // --- The site as an app ---------------------------------------------------

  /**
   * Installing, the way back where the window of an app has none, a new version
   * of the site, and the service worker (`worker.js`). Pages for staff who look
   * at a player have no mark `service-worker`, and get nothing of this.
   */
  const installed = (() => {
    const setting = meta('service-worker');
    const isApp = () => window.navigator.standalone === true || window.matchMedia('(display-mode: standalone)').matches;
    /** Only browsers of iPhone and iPad know the word. They install by hand and tell nobody. */
    const isApple = 'standalone' in window.navigator && window.navigator.maxTouchPoints > 0;
    let question = null;

    function drawInstall() {
      const isPossible = Boolean(setting) && !isApp() && Boolean(question || isApple);
      $$('[data-install]').forEach((button) => { (button.closest('li, p') || button).hidden = !isPossible; });
    }

    function explain() {
      const dialog = document.createElement('dialog');
      dialog.setAttribute('aria-labelledby', 'install-title');
      dialog.innerHTML = `<h2 id="install-title">${escapeHtml(t('shell.app.install'))}</h2><ol class="install-steps">${[t('shell.app.step_share'), t('shell.app.step_add'), t('shell.app.step_confirm')].map((step) => `<li>${escapeHtml(step)}</li>`).join('')}</ol><div class="dialog-actions"><button type="button" data-close autofocus>${escapeHtml(t('shell.close'))}</button></div>`;
      document.body.append(dialog);
      dialog.addEventListener('close', () => dialog.remove(), { once: true });
      openDialog(dialog);
    }

    async function install() {
      if (!question) return explain();
      const asked = question;
      question = null;
      asked.prompt();
      await asked.userChoice;
      // The browser asks once for each such event, and sends another if it was refused.
      drawInstall();
    }

    /** Android has a way back of its own; other windows of apps have none. */
    function drawBack() {
      const hasWay = window.navigation?.canGoBack ?? window.history.length > 1;
      $$('[data-back]').forEach((button) => { button.hidden = !setting || !isApp() || /Android/.test(window.navigator.userAgent) || !hasWay; });
    }

    function onNewVersion() {
      notify({ id: 'version', text: t('shell.app.update'), action: { label: t('shell.app.reload'), run: () => window.location.reload() } });
    }

    async function startWorker() {
      const { serviceWorker } = window.navigator;
      if (!serviceWorker || !setting) return;
      try {
        if (setting === 'off') {
          await Promise.all((await serviceWorker.getRegistrations()).map((one) => one.unregister()));
          const names = await window.caches.keys();
          await Promise.all(names.filter((name) => name.startsWith('universus-')).map((name) => window.caches.delete(name)));
          return;
        }
        const registration = await serviceWorker.register('/sw.js', { updateViaCache: 'none' });
        // Registering the same address again does not look for a new version.
        if (registration.active) registration.update().catch(() => { /* The next page asks again. */ });
        (await serviceWorker.ready).active.postMessage({ language });
      } catch (_) { /* Without a worker the site works as before. */ }
    }

    function start() {
      window.addEventListener('beforeinstallprompt', (event) => { event.preventDefault(); question = event; drawInstall(); });
      window.addEventListener('appinstalled', () => { question = null; drawInstall(); });
      document.addEventListener('click', (event) => {
        if (event.target.closest?.('[data-install]')) install();
        if (event.target.closest?.('[data-back]')) window.history.back();
      });
      document.addEventListener('universus:version', onNewVersion);
      drawInstall();
      drawBack();
      // The first page comes first: nothing of this competes with its files.
      const soonest = () => (window.requestIdleCallback || window.setTimeout)(startWorker);
      if (document.readyState === 'complete') soonest(); else window.addEventListener('load', soonest, { once: true });
    }

    return { start, drawBack };
  })();

