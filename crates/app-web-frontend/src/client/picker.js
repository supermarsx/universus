  // Keep the real form control and its value. Only replace the open menu on
  // engines where the browser cannot apply the app theme to native options.
  (() => {
    const forced = matchMedia('(forced-colors: active)');
    let dismiss;
    // Some engines still parse unsupported selectors inside @supports.
    // Ask about the property first, so they never need to parse ::picker.
    const sheet = document.querySelector('meta[name="picker-css"]')?.content;
    if (sheet && CSS.supports('appearance', 'base-select') &&
        ['select::picker(select)', 'select::picker-icon', 'select:open', 'option::checkmark']
          .every(selector => CSS.supports('selector(' + selector + ')'))) {
      const link = document.createElement('link');
      link.rel = 'stylesheet';
      link.href = sheet;
      link.addEventListener('error', installMenu, { once: true });
      document.head.append(link);
      return;
    }
    installMenu();

    function installMenu() {
      for (const type of ['mousedown', 'click', 'keydown']) document.addEventListener(type, handle, true);
    }
    function open(field) {
      dismiss?.();
      const menu = document.createElement('div');
      menu.className = 'field-menu';
      menu.setAttribute('role', 'listbox');
      menu.tabIndex = -1;
      menu.dir = getComputedStyle(field).direction;
      menu.lang = field.closest('[lang]')?.lang || document.documentElement.lang;
      const title = field.getAttribute('aria-label') || field.labels?.[0]?.innerText;
      if (field.hasAttribute('aria-labelledby')) menu.setAttribute('aria-labelledby', field.getAttribute('aria-labelledby'));
      else if (title) menu.setAttribute('aria-label', title);
      const items = [];
      let group;
      for (const option of field.options) {
        const owner = option.closest('optgroup');
        if (option.hidden || owner?.hidden || option.style.display === 'none') continue;
        if (owner && owner !== group) {
          const heading = document.createElement('div');
          heading.className = 'field-group';
          heading.textContent = owner.label;
          menu.append(heading);
        }
        group = owner;
        const row = document.createElement('div');
        row.id = 'field-option-' + option.index;
        row.setAttribute('role', 'option');
        row.setAttribute('aria-selected', String(option.selected));
        row.textContent = option.label;
        if (owner?.label) row.setAttribute('aria-label', owner.label + ' · ' + option.label);
        if (option.lang) row.lang = option.lang;
        if (option.classList.contains('locale-flag')) {
          const flag = document.createElement('span');
          flag.className = 'locale-flag';
          flag.lang = option.lang;
          flag.setAttribute('aria-hidden', 'true');
          row.prepend(flag);
        }
        if (option.matches(':disabled')) row.setAttribute('aria-disabled', 'true');
        else items.push({ option, row });
        menu.append(row);
      }
      if (!menu.childElementCount) return;
      const events = new AbortController();
      const listen = (target, type, fn) => target.addEventListener(type, fn, { capture: true, signal: events.signal });
      const topLayer = field.closest('dialog, [popover]');
      if (menu.showPopover) menu.popover = 'manual';
      (topLayer || document.body).append(menu);
      menu.showPopover?.();
      field.setAttribute('aria-expanded', 'true');
      function position() {
        const r = field.getBoundingClientRect();
        const width = Math.min(innerWidth - 16, Math.max(r.width, 224));
        menu.style.width = width + 'px';
        menu.style.left = Math.max(8, Math.min(innerWidth - width - 8, menu.dir === 'rtl' ? r.right - width : r.left)) + 'px';
        const below = innerHeight - r.bottom - 12;
        const above = r.top - 12;
        const up = below < Math.min(256, menu.scrollHeight) && above > below;
        menu.style.maxHeight = Math.min(384, innerHeight * .55, Math.max(48, up ? above : below)) + 'px';
        menu.style.top = Math.max(8, up ? r.top - menu.offsetHeight - 4 : r.bottom + 4) + 'px';
      }
      const observer = new MutationObserver(() => {
        if (!field.isConnected || field.matches(':disabled') || !field.getClientRects().length ||
            items.some(({option}) => option.closest('select') !== field || option.matches(':disabled'))) close();
      });
      function close(restore = false) {
        if (events.signal.aborted) return;
        events.abort();
        observer.disconnect();
        dismiss = null;
        menu.remove();
        field.removeAttribute('aria-expanded');
        if (restore && field.isConnected) field.focus({ preventScroll: true });
      }
      dismiss = close;
      function choose(item) {
        if (!item || field.matches(':disabled') || item.option.matches(':disabled') || item.option.closest('select') !== field) return;
        const changed = !item.option.selected;
        field.selectedIndex = item.option.index;
        close(true);
        if (changed) {
          field.dispatchEvent(new Event('input', { bubbles: true }));
          field.dispatchEvent(new Event('change', { bubbles: true }));
        }
      }
      let active = -1, prefix = '', last = 0;
      function move(index) {
        if (!items.length) return;
        items[active]?.row.classList.remove('is-active');
        active = (index + items.length) % items.length;
        const row = items[active].row;
        row.classList.add('is-active');
        menu.setAttribute('aria-activedescendant', row.id);
        row.scrollIntoView({ block: 'nearest' });
      }
      position();
      menu.focus({ preventScroll: true });
      move(Math.max(0, items.findIndex(item => item.option.selected)));
      observer.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['disabled', 'hidden', 'open'] });
      listen(window, 'resize', position);
      listen(window, 'scroll', event => { if (!menu.contains(event.target)) position(); });
      listen(document, 'pointerdown', event => { if (!menu.contains(event.target) && event.target !== field) close(); });
      listen(document, 'focusin', event => { if (!menu.contains(event.target)) close(); });
      listen(forced, 'change', () => close(true));
      listen(menu, 'click', event => choose(items.find(item => item.row.contains(event.target))));
      listen(menu, 'keydown', event => {
        if (event.key === 'Tab') { close(true); return; }
        if (event.metaKey || event.ctrlKey || event.isComposing) return;
        event.preventDefault();
        event.stopPropagation();
        const key = event.key;
        if (key === 'Escape') return close(true);
        if (key === 'Enter' || key === ' ') return choose(items[active]);
        if (key === 'ArrowDown') return move(active + 1);
        if (key === 'ArrowUp') return move(active - 1);
        if (key === 'Home') return move(0);
        if (key === 'End') return move(items.length - 1);
        if (key.length !== 1) return;
        const letter = key.toLocaleLowerCase();
        prefix = event.timeStamp - last > 650 || prefix === letter ? letter : prefix + letter;
        last = event.timeStamp;
        for (let i = 1; i <= items.length; i++) {
          const index = (active + i) % items.length;
          if (items[index].option.label.toLocaleLowerCase().startsWith(prefix)) return move(index);
        }
      });
    }
    function handle(event) {
      const field = event.target.closest?.('select');
      if (!field || field.multiple || field.size > 1 || field.matches(':disabled') || forced.matches || event.defaultPrevented) return;
      if (event.type === 'keydown') {
        if (!['Enter', ' ', 'ArrowDown', 'ArrowUp', 'F4'].includes(event.key) || event.ctrlKey || event.metaKey) return;
      } else if (event.button !== 0) return;
      event.preventDefault();
      if (event.type === 'mousedown') return;
      if (field.getAttribute('aria-expanded') === 'true') dismiss?.(true);
      else open(field);
    }
  })();
