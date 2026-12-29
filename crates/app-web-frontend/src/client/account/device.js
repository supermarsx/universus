  // Optional browser controls. Only the server can extend a session.
  const deviceSecurity = (() => {
    const options = [0, 5, 15, 30, 60];
    // A new sign-in must never inherit an expired idle deadline.
    const login = meta('login-mark') || pageMark;
    const preference = 'universus.device-security';
    const activity = 'universus.last-input';
    const defaults = { minutes: 0, warn: true, mask: false };
    let policy = defaults;
    let owner = '';
    let last = 0;
    let timer;
    let dismiss;
    let ending = false;
    let active = false;
    const valid = () => !ending && !signedOut && !!pageMark && !meta('staff-view') && cookieMark() === pageMark;
    const stored = key => {
      const value = JSON.parse(window.localStorage.getItem(key) || '{}');
      return value && typeof value === 'object' && !Array.isArray(value) ? value : {};
    };
    function clearWarning() {
      dismiss?.();
      dismiss = null;
    }
    function plan() {
      window.clearTimeout(timer);
      if (!valid() || !policy.minutes) return clearWarning();
      const left = last + policy.minutes * 60000 - Math.floor(serverNow());
      if (left <= 0) {
        ending = true;
        clearWarning();
        document.body.hidden = true;
        logOut();
        return;
      }
      const close = policy.warn && left <= 60000;
      if (!close) clearWarning();
      else if (!document.hidden && !dismiss) {
        dismiss = notify({ id: 'idle', tone: 'warn', title: t('account.device.title'),
          text: t('account.device.warning', { time: formatDateTime(last + policy.minutes * 60000) }) });
      }
      timer = window.setTimeout(sync, left - (policy.warn && !close ? 60000 : 0));
    }
    function sync() {
      if (!valid()) return;
      try {
        const value = stored(preference)[owner];
        policy = value && options.includes(value.minutes)
          ? { minutes: value.minutes, warn: value.warn !== false, mask: value.mask === true } : defaults;
        if (policy.minutes) {
          const recent = stored(activity);
          if (recent.mark === login && Number.isSafeInteger(recent.at) && recent.at > 0) {
            last = Math.max(last, Math.min(Math.floor(serverNow()), recent.at));
          } else if (!last) {
            last = Math.floor(serverNow());
            window.localStorage.setItem(activity, JSON.stringify({ mark: login, at: last }));
          }
        } else last = 0;
      } catch (_) { /* Keep the last known deadline if storage becomes unavailable. */ }
      plan();
    }
    function input(event) {
      if (!policy.minutes || !event.isTrusted || event.repeat || document.hidden || !valid()) return;
      const now = Math.floor(serverNow());
      if (now - last < 1000) return;
      // A suspended tab must check the shared deadline before the first input
      // can count. A stale page may never sign out the next account.
      if (now - last >= policy.minutes * 60000) {
        sync();
        if (!valid()) {
          event.preventDefault();
          event.stopImmediatePropagation();
          return;
        }
      }
      last = now;
      try { window.localStorage.setItem(activity, JSON.stringify({ mark: login, at: last })); }
      catch (_) { /* This tab's timer still runs. */ }
      plan();
    }
    function changed(event) {
      if (event.key === activity && event.newValue) {
        try {
          if (JSON.parse(event.newValue).mark !== login) {
            ending = true;
            window.clearTimeout(timer);
            clearWarning();
            return;
          }
        } catch (_) { return; }
      }
      if (!event.key || event.key === activity || event.key === preference) sync();
    }
    function start(me) {
      if (active || !me?.id || !valid()) return;
      owner = String(me.universeId || 0) + '/' + String(me.id);
      active = true;
      const gestures = ['pointerdown', 'keydown', 'wheel', 'touchstart', 'click'];
      for (const name of gestures) document.addEventListener(name, input, true);
      document.addEventListener('visibilitychange', sync);
      window.addEventListener('pageshow', sync);
      window.addEventListener('storage', changed);
      signedOutHandlers.add(() => {
        window.clearTimeout(timer);
        clearWarning();
        for (const name of gestures) document.removeEventListener(name, input, true);
        document.removeEventListener('visibilitychange', sync);
        window.removeEventListener('pageshow', sync);
        window.removeEventListener('storage', changed);
      });
      sync();
    }
    function save(next) {
      if (!active || !valid() || !options.includes(next.minutes)) return false;
      try {
        const all = stored(preference);
        all[owner] = next;
        if (next.minutes) window.localStorage.setItem(activity, JSON.stringify({ mark: login, at: Math.floor(serverNow()) }));
        window.localStorage.setItem(preference, JSON.stringify(all));
      } catch (_) { return false; }
      sync();
      return true;
    }
    function panel() {
      if (!active || !valid()) return '';
      return `<section class="panel"><h2>${escapeHtml(t('account.device.title'))}</h2>
        <p id="device-scope" class="field-hint">${escapeHtml(t('account.device.scope'))}</p>
        <form method="post" data-device-security aria-describedby="device-scope">
          ${choiceHtml({ fieldId: 'auto-logout', name: 'minutes', label: t('account.device.logout'), value: policy.minutes,
            options: options.map(minutes => [minutes, minutes ? t('account.device.minutes', { minutes }) : t('account.off')]) })}
          ${switchRow({ label: t('account.device.warn'), checked: policy.warn, disabled: !policy.minutes, data: { warn: 'idle' } })}
          ${switchRow({ label: t('account.device.mask'), detail: t('account.device.mask_hint'), checked: policy.mask, data: { mask: 'addresses' } })}
          <div class="button-row"><button type="submit">${escapeHtml(t('account.save'))}</button></div>${FORM_FEEDBACK}
        </form></section>`;
    }
    function wire(root, refresh) {
      const form = $('[data-device-security]', root);
      if (!form) return;
      const picker = $('#auto-logout', form);
      const warn = $('[data-warn]', form);
      const mask = $('[data-mask]', form);
      const update = event => {
        if (event.key && event.key !== preference) return;
        picker.value = String(policy.minutes);
        picker.dispatchEvent(new Event('change'));
        warn.checked = policy.warn;
        mask.checked = policy.mask;
        refresh();
      };
      window.addEventListener('storage', update);
      whenLeft(root, () => window.removeEventListener('storage', update));
      picker.addEventListener('change', () => { warn.disabled = !Number(picker.value); });
      form.addEventListener('submit', event => {
        event.preventDefault();
        if (!save({ minutes: Number(picker.value), warn: warn.checked, mask: mask.checked })) {
          feedback(form, t('account.device.failed'), true);
          return;
        }
        refresh();
        feedback(form, t('account.saved'));
      });
    }
    return { start, panel, wire, save, mask: () => active && policy.mask };
  })();
