
  // Index only translated labels and fixed destinations. No values, account
  // data or server requests are involved in a search.
  function settingsIndex(tabs) {
    const rows = [];
    function add(tab, key, label, selector, ...hints) {
      const path = '/account/' + tab;
      const title = tabs.get(path);
      if (!title) return;
      const name = t(label);
      const aliases = hints.map(hint => texts[hint] || hint);
      const words = settingWords([name, title, key, ...aliases].join(' '));
      rows.push({ path, key, selector, name, title, words, primary: settingWords(name) });
    }
    add('settings', 'profile', 'account.profile.title', 'h2', 'public.field.username');
    add('settings', 'language', 'account.language.title', '#language', 'account.language.label');
    if (typeof quickStart !== 'undefined' && quickStart.available()) add('settings', 'tour', 'shell.tour.title', '[data-tour-replay]', 'shell.tour.replay');
    add('settings', 'sidebar', 'account.sidebar.title', '#sidebar-settings', 'account.sidebar.auto', 'account.sidebar.manual');
    add('settings', 'keyboard', 'account.keyboard.title', '#keyboard-navigation', 'account.keyboard.enable');
    add('settings', 'avatar', 'shell.avatar.title', '[data-account-avatars]');
    add('settings', 'household', 'account.household.title', '#household-name', 'account.household.name');
    add('notifications', 'popup', 'account.notify.popup.title', '#notification-popup', 'account.notify.popup.hint');
    add('notifications', 'browser-alerts', 'account.browser.title', '#browser-notifications', 'account.browser.background', 'account.browser.preview', 'account.browser.silent', 'account.browser.cooldown', 'account.browser.request', 'account.browser.test');
    add('notifications', 'preset', 'account.notify.preset.title', '#notice-preset', 'account.notify.preset.quiet');
    for (const channel of ['inApp', 'sound', 'browser', 'email', 'sms']) {
      add('notifications', channel, 'account.notify.' + channel, '[data-channel="' + channel + '"]');
    }
    add('notifications', 'priority', 'account.notify.priority', '[data-priority]');
    for (const label of Object.keys(texts)) {
      if (!/^account\.notify\.type\.[a-z0-9_]+$/.test(label)) continue;
      const type = label.split('.').pop();
      add('notifications', 'notice-' + type, label, '[data-type="' + type + '"]');
    }
    const look = (key, selector, ...aliases) => add('appearance', key, 'account.look.' + key, selector, ...aliases);
    add('appearance', 'sidebar_items', 'account.sidebar.items', '#sidebar-items', 'account.sidebar.items_hint');
    add('appearance', 'mode', 'shell.mode.title', '[name="paletteMode"]:checked', 'shell.mode.dark', 'shell.mode.light', 'shell.mode.auto');
    look('themes', '[name="theme"]:checked');
    look('contrast', '[data-flag="highContrast"]');
    look('motion', '#look-motion', 'account.look.motion.reduced', 'effects');
    look('daytime', '#look-daytime', 'account.look.daytime.day', 'account.look.daytime.night');
    look('header', '#look-header');
    look('backdrop', '#look-backdrop');
    look('order_time', '#look-order_time', 'account.look.order_time.duration', 'account.look.order_time.total', 'account.look.order_time.both', 'account.look.order_time.finish', 'account.look.order_time_hint');
    look('queue_forecasts', '[data-flag="queueForecasts"]', 'account.look.building_forecasts');
    look('compare_forecasts', '[data-flag="compareForecasts"]', 'account.look.building_forecasts');
    look('notices', '#dismissed-notices', 'account.look.reset_notices');
    look('forecast_notice', '[data-flag="showForecastNotice"]');
    look('confirm_queue_payment', '[data-flag="confirmQueuePayment"]');
    look('silo_notice', '[data-flag="showSiloNotice"]');
    add('appearance', 'shop', 'commerce.shop_notice', '[data-flag="showShopNotice"]');
    look('dm', '#look-dm', 'account.look.messages', 'dms', 'direct messages');
    look('badge_style', '#look-badge-style', 'account.look.badge_style.role', 'account.look.badge_style.group', 'account.look.badge_style.staff');
    look('badge_places', '[data-flag="showStaffBadge"]', 'account.look.badge_mod', 'account.look.badge_admin');
    look('chat_show', '[data-flag="floatingChat"]', 'account.look.chat');
    look('chat_side', '#look-chat_side', 'account.look.chat');
    look('chat_unread', '[data-flag="chatUnread"]', 'account.look.chat');
    look('chat_scroll', '[data-flag="chatAutoScroll"]', 'account.look.chat', 'autoscroll');
    look('own', '#own-css', 'CSS', 'account.look.css_label');
    add('security', 'login', 'account.sign_in.title', 'h2', 'oauth', 'google', 'discord');
    add('security', 'idle', 'account.device.logout', '#auto-logout', 'account.device.warn', 'account.device.title');
    add('security', 'mask', 'account.device.mask', '[data-mask="addresses"]', 'account.sessions.network');
    add('security', 'sessions', 'account.sessions.title', '[data-sessions] h2', 'account.sessions.end_all');
    add('2fa', 'factor', 'page.account.2fa', 'h2', '2FA', 'TOTP', 'MFA', 'account.two_step.start');
    add('2fa', 'passkeys', 'account.passkey.title', '[data-passkeys] h2', 'webauthn');
    add('2fa', 'codes', 'account.two_step.codes_title', '[data-renew]');
    add('2fa', 'mail', 'account.login_mail.title', 'section:last-child h2, [data-passkeys] + section h2');
    add('password', 'password', 'page.account.password', 'input[name="current"], a[href="/forgot-password"]', 'account.sign_in.password_change');
    add('email', 'verification', 'account.email.current', 'h2', 'public.email.resend');
    add('email', 'email', 'account.email.change', '#new-email');
    add('phone', 'phone', 'account.phone.number', '#phone-number', 'account.phone.verify');
    add('assistants', 'apps', 'account.assistants.apps', 'h2', 'MCP');
    add('assistants', 'tokens', 'account.assistants.tokens', 'section:nth-of-type(2) h2', 'MCP');
    add('assistants', 'create', 'account.assistants.create', '#token-name', 'MCP');
    add('assistants', 'setup', 'account.assistants.setup', 'section:last-of-type h2', 'MCP');
    for (const key of ['requests', 'ads', 'analytics', 'messages']) add('privacy', key, 'account.privacy.' + key, '#' + key + ' h2');
    add('privacy', 'export', 'account.privacy.export', '[data-kind="export"] h2', 'account.privacy.download');
    add('privacy', 'correct', 'account.privacy.correct', '#correct-username', 'account.privacy.new_username');
    add('privacy', 'restrict', 'account.privacy.restrict', '[data-kind="restriction"] h2, .is-restricted h2');
    add('privacy', 'erase', 'account.privacy.erase', '[data-kind="erasure"] h2', 'account.search.delete');
    return rows;
  }

  const settingWords = value => value.toLowerCase().normalize('NFD').replace(/\p{M}/gu, '').replace(/[^\p{L}\p{N}]+/gu, ' ').trim();

  function settingsMatches(rows, value) {
    const query = settingWords(value);
    if (!query) return [];
    const words = query.split(' ');
    const score = row => row.primary === query ? 0 : row.primary.startsWith(query) ? 1 : row.primary.includes(query) ? 2 : 3;
    return rows.filter(row => words.every(word => row.words.includes(word))).sort((a, b) => score(a) - score(b));
  }

  function settingsSearch(root, drawn) {
    const frame = root.closest('.settings-frame');
    const tabs = new Map($$('.settings-tabs a', frame).map(a => [a.getAttribute('href'), a.textContent.trim()]));
    const index = settingsIndex(tabs);
    const box = document.createElement('div');
    box.className = 'settings-search';
    box.setAttribute('role', 'search');
    box.innerHTML = `<label class="sr-only" for="settings-search">${escapeHtml(t('account.search.label'))}</label>
      <input id="settings-search" type="search" autocomplete="off" maxlength="100" placeholder="${escapeHtml(t('account.search.label'))}" aria-controls="settings-results">
      <span role="status" aria-atomic="true"></span><ul id="settings-results" hidden></ul>`;
    frame.prepend(box);
    const input = $('input', box);
    const count = $('[role="status"]', box);
    const list = $('ul', box);
    const clear = () => {
      input.value = '';
      count.textContent = '';
      list.replaceChildren();
      list.hidden = true;
    };
    const focus = item => {
      if (!item || !frame.isConnected) return;
      const view = $('.account-view', frame);
      let target = $(item.selector, view);
      if (target?.closest('[hidden]') || target?.matches(':disabled')) target = null;
      if (!target) {
        count.textContent = t('account.search.unavailable');
        target = $('h2', view) || view;
      }
      if (target.matches('#keyboard-navigation, #sidebar-settings, [data-account-avatars]')) {
        target = $('[data-keyboard], [data-sidebar-mode]', target) || $('h2', target) || target;
      }
      if (target.tabIndex < 0) target.tabIndex = -1;
      target.focus({ preventScroll: true });
      target.scrollIntoView({ block: 'center' });
    };
    const go = key => {
      const item = index.find(row => row.path === location.pathname && row.key === key);
      if (!item) return;
      if (item.key === 'keyboard' || item.key === 'sidebar' || item.key === 'avatar') {
        const panel = $(item.selector, root);
        if (panel && (panel.hidden || !panel.children.length) && !meta('staff-view')) {
          const wait = new MutationObserver(() => {
            if (panel.hidden || !panel.children.length) return;
            wait.disconnect();
            if (document.activeElement === input || root.contains(document.activeElement)) return;
            focus(item);
          });
          wait.observe(panel, { childList: true });
          window.setTimeout(() => wait.disconnect(), 8000);
          return;
        }
      }
      focus(item);
    };
    input.addEventListener('input', () => {
      const matches = settingsMatches(index, input.value);
      list.hidden = !matches.length;
      count.textContent = !input.value.trim() ? '' : matches.length ? t('account.search.count', { count: matches.length }) : t('account.search.none');
      list.innerHTML = matches.map(row => `<li><a href="${row.path}?setting=${row.key}" data-setting-result="${row.key}"><strong>${escapeHtml(row.name)}</strong><small>${escapeHtml(row.title)}</small></a></li>`).join('');
      list.scrollTop = 0;
    });
    box.addEventListener('keydown', event => {
      if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        clear();
        input.focus();
        return;
      }
      const links = $$('a', list);
      if (!links.length) return;
      if (event.target === input && event.key === 'Enter') {
        event.preventDefault();
        links[0].click();
      } else if (['ArrowDown', 'ArrowUp'].includes(event.key)) {
        event.preventDefault();
        const all = [input, ...links];
        all[(all.indexOf(event.target) + (event.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length].focus();
      }
    });
    list.addEventListener('click', event => {
      const link = event.target.closest('a');
      if (!link || link.pathname !== location.pathname || event.button || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      // Preserve same-tab drafts. Other tabs follow the standard page switcher.
      event.preventDefault();
      const address = new URL(location.href);
      address.searchParams.set('setting', link.dataset.settingResult);
      address.hash = '';
      window.history.replaceState(window.history.state, '', address);
      clear();
      drawn.then(() => go(link.dataset.settingResult));
    });
    const requested = new URLSearchParams(location.search).get('setting');
    if (requested) drawn.then(() => {
      if (root.isConnected && !box.contains(document.activeElement) && !root.contains(document.activeElement)) go(requested);
    });
  }
