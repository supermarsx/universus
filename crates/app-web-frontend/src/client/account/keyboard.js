  // Only game pages are destinations. The server chooses keys, never URLs.
  const keyboardNavigation = (() => {
    const places = ['overview', 'buildings', 'research', 'shipyard', 'fleet',
      'galaxy', 'messages', 'alliance', 'chat', 'leaderboard',
      'defences', 'missiles', 'moons', 'reports', 'simulator', 'notifications',
      'marketplace', 'achievements', 'players', 'shop', 'matrix-shop', 'vacation'];
    const preferences = '/api/themes/user/preferences';
    const valid = value => typeof value === 'string' && /^[a-z0-9]?$/.test(value);
    function complete(keys) {
      if (!places.every(name => valid(keys?.[name]))) return false;
      const used = places.map(name => keys[name]).filter(Boolean);
      return new Set(used).size === used.length;
    }
    // The bell shares this preference refresh even when no shortcuts are bound.
    let bindings = new Map(), revision = 0, popup = false;
    function apply(look) {
      revision++;
      if (typeof desktopSidebar !== 'undefined') desktopSidebar.apply(look);
      const showPopup = !signedOut && !meta('staff-view') && look?.notificationPopupAllowed === true && look.notificationPopup === true;
      if (popup !== showPopup) {
        popup = showPopup;
        document.dispatchEvent(new CustomEvent('notificationpopupchange'));
      }
      bindings.clear();
      const keys = look?.keyboardKeys;
      const enabled = !signedOut && !meta('staff-view') && look?.keyboardNavigationAllowed === true &&
        look.keyboardNavigation === true && complete(keys);
      for (const link of $$('a.nav-link[href]')) {
        const name = link.getAttribute('href').slice(1);
        if (!places.includes(name)) continue;
        link.removeAttribute('aria-keyshortcuts');
        link.removeAttribute('data-hotkey');
        if (enabled && keys[name]) {
          bindings.set(keys[name], '/' + name);
          link.setAttribute('aria-keyshortcuts', keys[name]);
          link.dataset.hotkey = keys[name].toUpperCase();
        }
      }
    }

    function press(event) {
      if (!bindings.size || signedOut || document.hidden || event.defaultPrevented ||
          event.isComposing || event.keyCode === 229 || event.repeat ||
          event.ctrlKey || event.metaKey || event.altKey || event.shiftKey ||
          !/^[a-zA-Z0-9]$/.test(event.key)) return;
      const path = bindings.get(event.key.toLowerCase());
      if (!path || path === location.pathname || !document.getSelection()?.isCollapsed) return;
      if ($('dialog[open], [aria-modal="true"]:not([hidden]), .universe-shut')) return;
      const controls = 'form,input,textarea,select,button,summary,[contenteditable],[role="textbox"],[role="combobox"],[role="listbox"],[role="menu"],[role="slider"],[role="grid"],[role="tablist"],[role="tree"]';
      if (event.composedPath().some(node => node.isContentEditable || node.matches?.(controls))) return;
      event.preventDefault();
      openPage(path);
    }

    async function read() {
      if (document.hidden || signedOut) return;
      const mine = ++revision;
      const answer = await captureApi('/api/themes/current', { fresh: true });
      if (mine === revision && answer.ok) apply(answer.value);
    }
    function start() {
      if (meta('staff-view')) return;
      document.addEventListener('keydown', press);
      document.addEventListener('lookchange', read);
      document.addEventListener('visibilitychange', read);
      const timer = window.setInterval(read, 60000);
      const stop = realtime.on(event => { if (event.type === 'resync') read(); });
      signedOutHandlers.add(() => {
        stop();
        document.removeEventListener('keydown', press);
        document.removeEventListener('lookchange', read);
        document.removeEventListener('visibilitychange', read);
        window.clearInterval(timer);
        apply(null);
      });
      read();
    }

    async function settings(panel) {
      if (meta('staff-view')) return;
      const answer = await captureApi(preferences, { fresh: true });
      if (!panel.isConnected || signedOut) return;
      panel.hidden = false;
      if (!answer.ok) return failure(panel, new Error(answer.error), () => settings(panel));
      const look = answer.value;
      apply(look);
      const word = key => escapeHtml(t(key));
      const heading = `<h2>${word('account.keyboard.title')}</h2>`;
      if (!look.keyboardNavigationAllowed || !complete(look.keyboardKeys)) {
        panel.innerHTML = heading + `<p>${word('account.keyboard.unavailable')}</p>`;
        return;
      }
      const fields = places.map(name => `<label><span>${escapeHtml(t('page.' + name))}</span>
        <input type="text" name="${name}" maxlength="1" autocomplete="off" autocapitalize="off" spellcheck="false"
          aria-describedby="keyboard-hint" dir="ltr"></label>`).join('');
      panel.innerHTML = heading + switchRow({ label: t('account.keyboard.enable'), detail: t('account.keyboard.detail'),
        checked: look.keyboardNavigation, data: { keyboard: 'on' } }) +
        `<form method="post" class="stacked-form" novalidate>
          <p id="keyboard-hint" class="field-hint">${word('account.keyboard.hint')}</p>
          <div class="keyboard-grid">${fields}</div>
          <div class="button-row"><button type="submit">${word('account.save')}</button>
            <button type="button" class="secondary" data-keyboard-reset>${word('account.keyboard.reset')}</button></div>
          ${FORM_FEEDBACK}</form>`;
      const toggle = $('[data-keyboard]', panel);
      const form = $('form', panel);
      const inputs = $$('input', form);
      const reset = $('[data-keyboard-reset]', form);
      let busy = false;
      function paint(value) {
        toggle.checked = value.keyboardNavigation;
        for (const field of inputs) {
          field.value = value.keyboardKeys[field.name];
          field.removeAttribute('aria-invalid');
        }
      }
      paint(look);
      async function save(change) {
        if (busy) return;
        busy = true;
        const focused = document.activeElement;
        const controls = $$('button,input', panel);
        for (const field of controls) field.disabled = true;
        try {
          const value = await api(preferences, { method: 'PUT', body: jsonBody(change) });
          if (signedOut) return;
          apply(value);
          if (!panel.isConnected) return;
          if (!value.keyboardNavigationAllowed) return settings(panel);
          if (change.keyboardKeys) paint(value);
          feedback(form, t('account.saved'));
        } catch (error) {
          if ('keyboardNavigation' in change) toggle.checked = !change.keyboardNavigation;
          feedback(form, error.message, true);
        } finally {
          busy = false;
          for (const field of controls) field.disabled = false;
          if (document.activeElement === document.body && panel.contains(focused)) focused.focus({ preventScroll: true });
        }
      }
      toggle.addEventListener('change', () => save({ keyboardNavigation: toggle.checked }));
      reset.addEventListener('click', () => save({ keyboardKeys: {} }));
      form.addEventListener('focusin', event => { if (event.target.matches('input')) event.target.select(); });
      form.addEventListener('input', () => {
        for (const field of inputs) field.removeAttribute('aria-invalid');
        feedback(form, '');
      });
      form.addEventListener('submit', event => {
        event.preventDefault();
        const keys = Object.fromEntries(inputs.map(field => [field.name, field.value.toLowerCase()]));
        const invalid = inputs.filter(field => !valid(keys[field.name]));
        const duplicates = inputs.filter(field => keys[field.name] && inputs.some(other => other !== field && keys[field.name] === keys[other.name]));
        const problem = invalid.length ? invalid : duplicates;
        if (problem.length) {
          for (const field of problem) field.setAttribute('aria-invalid', 'true');
          feedback(form, t(invalid.length ? 'account.keyboard.invalid' : 'account.keyboard.duplicate'), true);
          return problem[0].focus();
        }
        save({ keyboardKeys: keys });
      });
    }
    return { start, settings, apply, notificationPopup: () => popup };
  })();
