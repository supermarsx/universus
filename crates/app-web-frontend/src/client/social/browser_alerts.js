
  // Game tabs receive events over the authenticated live connection. Device
  // permission belongs to this origin and must never be inferred from a save.
  const browserAlerts = (() => {
    const path = '/api/notifications/browser';
    let current, lastShown = -Infinity;
    const permission = () => {
      try {
        if (!globalThis.isSecureContext || !globalThis.Notification || !Notification.requestPermission) return 'unsupported';
        return Notification.permission;
      } catch (_) { return 'unsupported'; }
    };
    async function request() {
      if (meta('staff-view') || signedOut) return false;
      if (permission() !== 'default') return permission() === 'granted';
      try { return await Notification.requestPermission() === 'granted'; }
      catch (_) { return false; }
    }
    function apply(settings) { current = settings; }
    async function policy() {
      if (signedOut || meta('staff-view')) return null;
      const response = await captureApi(path, { cache: 'no-store' });
      if (!response.ok || signedOut) return null;
      apply(response.value);
      return current;
    }
    async function display(title, body, tag, address, silent) {
      if (permission() !== 'granted' || signedOut || meta('staff-view')) return false;
      const icon = document.querySelector('link[rel="apple-touch-icon"]')?.href;
      const options = { body, tag, silent, icon, lang: language };
      // Persistent notifications also work on mobile platforms that reject
      // the page constructor. Only pass an internal route to the worker.
      try {
        if (meta('service-worker') === 'on' && navigator.serviceWorker) {
          const reg = await navigator.serviceWorker.getRegistration();
          if (reg?.active && reg.showNotification && !signedOut) {
            await reg.showNotification(title, { ...options, data: { address } });
            return true;
          }
        }
      } catch (_) { /* A desktop browser may still accept a page notification. */ }
      if (signedOut) return false;
      try {
        const alert = new Notification(title, options);
        alert.onclick = () => {
          alert.close();
          if (!signedOut) { window.focus(); openPage(address); }
        };
        return true;
      } catch (_) { return false; }
    }
    async function test() {
      const settings = await policy();
      if (!settings?.allowed || !settings.enabled) return false;
      return display(t('account.browser.title'), t('social.browser.sample'), 'universus-test',
        '/account/notifications#browser-notifications', settings.silent);
    }
    async function deliver(items) {
      if (!items.length || permission() !== 'granted') return;
      const settings = await policy();
      if (!settings?.allowed || !settings.enabled || (settings.backgroundOnly && document.visibilityState === 'visible')) return;
      const eligible = items.filter(item => item.priority >= Math.max(settings.minPriority, settings.priorityFloor));
      const [first] = eligible;
      const cooldown = Math.max(settings.cooldownSeconds, settings.minCooldownSeconds) * 1000;
      const now = performance.now();
      if (!first || now - lastShown < cooldown) return;
      const previous = lastShown;
      lastShown = now;
      const one = eligible.length === 1;
      const preview = one && settings.previewAllowed && settings.showPreview;
      const title = preview ? noticeTitle(first) : one ? t('social.browser.private') : t('social.notices.several', { count: eligible.length });
      const sent = await display(title, preview ? noticeText(first) : '', `universus-${first.id}`,
        one && noticeAddress(first) || '/notifications', settings.silent);
      if (!sent && lastShown === now) lastShown = previous;
    }
    async function invite(target) {
      if (!target || !['default','granted'].includes(permission())) return;
      const settings = await policy();
      if (!target.isConnected || !settings?.allowed || !settings.promptAllowed || settings.promptDismissed ||
          (settings.enabled && permission() === 'granted')) return;
      const prefs = await captureApi('/api/notifications/preferences', { fresh: true });
      if (!target.isConnected || !prefs.ok || signedOut) return;
      const selected = prefs.value.some(row => row.browser && (row.inApp || row.mandatory));
      if (!selected && !prefs.value.some(row => row.type === 'under_attack' && (row.inApp || row.mandatory))) return;
      target.innerHTML = `<div class="browser-invite">
        <h3>${icon('alerts')}${escapeHtml(t('account.browser.title'))}</h3>
        <p>${escapeHtml(t(selected ? 'social.browser.selected' : 'social.browser.attack'))}</p>
        <div class="button-row">
          <button type="button" class="compact-button" data-allow>${escapeHtml(t('account.browser.enable'))}</button>
          <a href="/account/notifications#browser-notifications">${escapeHtml(t('page.account.notifications'))}</a>
          <button type="button" class="secondary compact-button" data-dismiss>${escapeHtml(t('social.browser.dismiss'))}</button>
        </div><p class="form-feedback" role="status"></p></div>`;
      target.hidden = false;
      let busy = false;
      const allow = $('[data-allow]', target);
      async function choose(enable) {
        if (busy) return;
        busy = true;
        try {
          if (enable && !await request()) {
            feedback(target, t('social.notices.browser_refused'), true);
            allow.disabled = permission() === 'denied';
            return;
          }
          if (signedOut || !target.isConnected) return;
          if (enable && !selected) {
            await api('/api/notifications/preferences/under_attack', { method: 'PUT', body: jsonBody({ browser: true }) });
          }
          const change = enable ? { enabled: true, promptDismissed: true } : { promptDismissed: true };
          apply(await api(path, { method: 'PUT', body: jsonBody(change) }));
          target.hidden = true;
          if (enable) notify({ tone: 'good', id: 'account', text: t('social.notices.saved') });
        } catch (error) { feedback(target, reasonOf(error), true); }
        finally { busy = false; }
      }
      allow.addEventListener('click', () => withButtonLock(allow, () => choose(true)));
      $('[data-dismiss]', target).addEventListener('click', () => choose(false));
    }
    return { permission, request, apply, test, deliver, invite, policy };
  })();
