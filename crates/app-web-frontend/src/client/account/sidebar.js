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
        if (expanded && !event.detail) (Array.from(rail.querySelectorAll('a.nav-link')).filter(link => link.getClientRects().length)
          .sort((a,b) => Number(b.matches('.active')) - Number(a.matches('.active')))[0])?.focus();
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

    const original = new WeakMap();
    const pinned = path => path === '/account/settings' || path === '/account/appearance';
    const pathOf = row => row.querySelector('a.nav-link').getAttribute('href');

    function arrange(items) {
      const order = new Map(items.order.map((path, i) => [path, i]));
      const rank = row => order.get(pathOf(row)) ?? order.size;
      const groups = [];
      for (const list of document.querySelectorAll('.rail-links .nav-group, #menu-dialog .nav-group')) {
        const heading = list.previousElementSibling;
        if (!heading?.matches('.nav-heading')) continue;
        if (!original.has(list)) original.set(list, Array.from(list.children));
        const rows = original.get(list).slice().sort((a,b) => rank(a) - rank(b));
        rows.forEach((row,i) => {
          if (list.children[i] !== row) list.insertBefore(row, list.children[i]);
          row.toggleAttribute('data-sidebar-hidden', !pinned(pathOf(row)) && items.hidden.includes(pathOf(row)));
        });
        if (list.closest('.rail-links')) groups.push({ title:heading.textContent.trim(), rows });
      }
      return groups;
    }

    function editItems(allowed, items, groups) {
      const panel = $('#sidebar-items');
      if (!panel) return;
      panel.hidden = !allowed || !groups.length;
      if (panel.hidden) {
        panel.replaceChildren();
        delete panel.dataset.layout;
        return;
      }
      const layout = JSON.stringify(items);
      if (panel.dataset.layout === layout || panel.querySelector('[data-dirty]')) return;
      panel.dataset.layout = layout;
      const word = (key, values) => escapeHtml(t(key, values));
      panel.innerHTML = `<h2>${word('account.sidebar.items')}</h2><p class="field-hint">${word('account.sidebar.items_hint')}</p>
        <fieldset></fieldset>
        <div class="button-row"><button type="button" data-save-items disabled>${word('account.save')}</button>
        <button type="button" class="secondary" data-reset-items>${word('account.sidebar.reset')}</button></div>
        <p class="form-feedback" role="status"></p>`;
      const fields = $('fieldset',panel), save = $('[data-save-items]',panel), reset = $('[data-reset-items]',panel);
      const changed = () => {
        fields.dataset.dirty = '';
        save.disabled = false;
        feedback(panel, '');
      };
      for (const {title, rows} of groups) {
        const group = document.createElement('details');
        group.open = !fields.childElementCount;
        group.innerHTML = `<summary>${escapeHtml(title)} <small></small></summary>`;
        fields.append(group);
        const update = () => {
          $('small',group).textContent = group.querySelectorAll('input:checked').length + ' / ' + rows.length;
          for (const row of group.querySelectorAll('[data-item]')) {
            $('[data-up]',row).disabled = !row.previousElementSibling.matches('[data-item]');
            $('[data-down]',row).disabled = !row.nextElementSibling;
          }
        };
        for (const source of rows) {
          const path = pathOf(source);
          const name = $('a.nav-link > span',source).textContent.trim();
          const row = document.createElement('div');
          row.dataset.item = path;
          row.innerHTML = `<label><input type="checkbox"${source.hasAttribute('data-sidebar-hidden') ? '' : ' checked'}${pinned(path) ? ' disabled' : ''}>${escapeHtml(name)}</label>`;
          for (const up of [true,false]) {
            const move = document.createElement('button');
            move.type = 'button';
            move.className = 'tool';
            move.setAttribute(up ? 'data-up' : 'data-down','');
            move.title = t(up ? 'account.sidebar.up' : 'account.sidebar.down', { name });
            move.setAttribute('aria-label',move.title);
            move.innerHTML = icon('chevron');
            move.onclick = () => {
              if (up) row.previousElementSibling.before(row);
              else row.nextElementSibling.after(row);
              update();
              changed();
              (move.disabled ? $('button:enabled',row) : move).focus();
            };
            row.append(move);
          }
          group.append(row);
        }
        group.onchange = () => { update(); changed(); };
        update();
      }
      async function persist(sidebarItems) {
        const clean = save.disabled;
        fields.disabled = reset.disabled = save.disabled = true;
        feedback(panel, '');
        try {
          const look = await api('/api/themes/user/preferences', {method:'PUT',body:jsonBody({ sidebarItems })});
          if (signedOut) return;
          delete fields.dataset.dirty;
          const opened = Array.from(fields.children,group => group.open);
          if (!sidebarItems.order.length) delete panel.dataset.layout;
          keyboardNavigation.apply(look);
          if (panel.isConnected && !panel.hidden) {
            Array.from($('fieldset',panel).children).forEach((group,i) => { group.open = opened[i]; });
            feedback(panel,t('account.saved'));
          }
        } catch (error) {
          save.disabled = clean;
          feedback(panel,error.message,true);
        } finally {
          fields.disabled = reset.disabled = false;
        }
      }
      save.onclick = () => {
        const rows = Array.from(fields.querySelectorAll('[data-item]'));
        const path = row => row.dataset.item;
        persist({ hidden:rows.filter(row => !$('input',row).checked).map(path), order:rows.map(path) });
      };
      reset.onclick = () => persist({hidden:[],order:[]});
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
      const items = allowed && look.sidebarItems || {hidden:[],order:[]};
      const groups = arrange(items);
      if (!signedOut && look) {
        settings(allowed);
        editItems(allowed, items, groups);
      }
    }
    desktop.addEventListener('change', attach);
    return { apply };
  })();
