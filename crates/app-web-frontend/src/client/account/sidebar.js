// Shares the account preference refresh used by keyboard shortcuts.
  const desktopSidebar = (() => {
    const storage = 'universus.sidebar';
    const desktop = window.matchMedia('(min-width: 48rem)');
    let mode = 'fixed', collapsed = false, expanded = false;
    let button, rail, listeners, timeout, edgeWait, saving = false;

    function display(show) {
      if (!button || expanded === show && button.hasAttribute('aria-expanded')) return;
      expanded = show;
      button.setAttribute('aria-expanded', String(show));
      button.title = t(show ? 'account.sidebar.hide' : 'account.sidebar.show');
      button.setAttribute('aria-label', button.title);
      button.innerHTML = show ? icon('sidebar-hide') : icon('sidebar-show');
      rail.hidden = !show;
    }

    function disconnect() {
      listeners?.abort();
      clearTimeout(timeout);
      clearTimeout(edgeWait);
      timeout = edgeWait = null;
      if (!button) return;
      rail.hidden = false;
      delete rail.dataset.sidebar;
      button.remove();
      button = null;
    }

    function attach() {
      disconnect();
      if (mode === 'fixed' || !desktop.matches || signedOut) return;
      rail = $('.frame > .rail');
      const deck = $('header.deck');
      if (!rail || !deck) return;
      if (!rail.id) rail.id = 'desktop-navigation';
      rail.dataset.sidebar = mode;
      button = document.createElement('button');
      button.type = 'button';
      button.className = 'tool sidebar-toggle';
      button.setAttribute('aria-controls', rail.id);
      deck.prepend(button);
      display(mode === 'manual' && !collapsed);
      listeners = new AbortController();
      const options = { signal: listeners.signal };
      button.addEventListener('click', event => {
        clearTimeout(timeout);
        clearTimeout(edgeWait);
        edgeWait = null;
        display(!expanded);
        if (mode === 'manual') {
          collapsed = !expanded;
          try {
            if (collapsed) sessionStorage.setItem(storage, 'hidden');
            else sessionStorage.removeItem(storage);
          } catch { /* Persistence is optional in private windows. */ }
        }
        if (expanded && !event.detail) ($('a.nav-link.active', rail) || $('a.nav-link', rail))?.focus();
      }, options);
      if (mode !== 'auto') return;
      const inside = node => rail.contains(node) || button.contains(node);
      const close = () => {
        clearTimeout(timeout);
        clearTimeout(edgeWait);
        timeout = edgeWait = null;
        display(false);
      };
      const leave = () => {
        clearTimeout(timeout);
        timeout = setTimeout(() => {
          timeout = null;
          if (!rail.matches(':hover, :focus-within') && !button.matches(':hover')) close();
        }, 280);
      };
      document.addEventListener('pointermove', event => {
        if (event.pointerType !== 'mouse') return;
        if (expanded) {
          if (inside(event.target)) {
            clearTimeout(timeout);
            timeout = null;
          }
          else if (!rail.matches(':focus-within') && !timeout) leave();
          return;
        }
        const edge = document.dir === 'rtl' ? document.documentElement.clientWidth - event.clientX : event.clientX;
        if (edge > 6 || event.clientY < deck.getBoundingClientRect().bottom) {
          clearTimeout(edgeWait);
          edgeWait = null;
        } else if (!edgeWait) {
          edgeWait = setTimeout(() => { edgeWait = null; display(true); }, 140);
        }
      }, { ...options, passive: true });
      for (const node of [rail, button]) {
        node.addEventListener('pointerleave', leave, options);
        node.addEventListener('focusout', leave, options);
      }
      document.addEventListener('pointerdown', event => {
        if (!inside(event.target)) close();
      }, options);
      document.addEventListener('focusin', event => {
        if (!inside(event.target)) close();
      }, options);
      document.addEventListener('keydown', event => {
        if (event.key !== 'Escape' || !expanded || event.defaultPrevented || $('dialog[open]')) return;
        close();
        button.focus({ preventScroll: true });
      }, options);
      rail.addEventListener('click', event => {
        if (event.target.closest('a.nav-link') && !event.ctrlKey && !event.metaKey) close();
      }, options);
    }

    function settings(allowed) {
      const panel = $('#sidebar-settings');
      if (!panel) return;
      const word = key => escapeHtml(t(key));
      panel.hidden = false;
      if (!allowed) {
        panel.innerHTML = `<h2>${word('account.sidebar.title')}</h2><p class="field-hint">${word('account.sidebar.disabled')}</p>`;
        return;
      }
      if (!$('[data-sidebar-mode]', panel)) {
        panel.innerHTML = `<label for="desktop-mode">${word('account.sidebar.title')}</label>
          <select id="desktop-mode" data-sidebar-mode aria-describedby="desktop-hint">
            <option value="fixed">${word('account.sidebar.fixed')}</option>
            <option value="manual">${word('account.sidebar.manual')}</option>
            <option value="auto">${word('account.sidebar.auto')}</option>
          </select>
          <p id="desktop-hint" class="field-hint">${word('account.sidebar.hint')}</p>
          <p class="form-feedback" role="status"></p>`;
        const select = $('[data-sidebar-mode]', panel);
        select.addEventListener('change', async () => {
          if (saving) return;
          saving = select.disabled = true;
          feedback(panel, '');
          try {
            const look = await api('/api/themes/user/preferences', {
              method:'PUT', body:jsonBody({ sidebarMode: select.value })
            });
            if (signedOut) return;
            saving = false;
            keyboardNavigation.apply(look);
            if (panel.isConnected && select.isConnected) feedback(panel, t('account.saved'));
          } catch (error) {
            select.value = mode;
            if (select.isConnected) feedback(panel, error.message, true);
          } finally {
            saving = select.disabled = false;
          }
        });
      }
      if (!saving) $('[data-sidebar-mode]', panel).value = mode;
    }

    function apply(look) {
      const allowed = !signedOut && !meta('staff-view') && look?.sidebarAllowed === true;
      const next = allowed && ['manual', 'auto'].includes(look.sidebarMode) ? look.sidebarMode : 'fixed';
      if (next !== mode) {
        mode = next;
        collapsed = false;
        try {
          if (mode === 'manual') collapsed = sessionStorage.getItem(storage) === 'hidden';
          else sessionStorage.removeItem(storage);
        } catch { /* No storage. */ }
        attach();
      }
      if (!signedOut && look) settings(allowed);
    }
    desktop.addEventListener('change', attach);
    return { apply };
  })();
