
  // --- One window about a thing: building, technology, unit, officer, resource ---

  /** The part before the dash of a symbol: how a thing of that kind is described. */
  const THING_TEXTS = {
    b: aboutBuilding, t: aboutTech, u: aboutUnit, o: () => '', p: () => '',
    r: (key) => described(`gameplay.resource_about.${key}`)
  };
  /** `b-metal_mine` is a thing; `research` and `l-shield` are only signs. */
  const isThing = (symbol) => /^[btuorp]-/.test(symbol);

  /** The name of a thing as a button that opens its window. */
  const thingLink = (symbol, name) => (isThing(symbol)
    ? `<button type="button" class="thing-link" data-thing="${escapeHtml(symbol)}" aria-haspopup="dialog">${escapeHtml(name)}</button>`
    : escapeHtml(name));

  /** The parts of a card that are worth repeating. They have no ids and no controls. */
  const THING_FACTS = '.order-head > span, .requirements, .effects, .order-reason, .order-pay > .cost, .shop-card > .cost, .item-price, .money-list, .card-output';

  /**
   * The large picture once there is one, and until then the small design, only
   * as large as it is sharp. It is made here and not with the page, so nothing
   * is loaded for a window that nobody opens.
   */
  function thingPicture(symbol, { level = 0, place = null } = {}) {
    const key = symbol === 'r-darkMatter' ? 'dark_matter' : symbol.slice(2);
    return art.html(key, { size: 320, level, place, lazy: false, catalogue: /^[btu]-/.test(symbol) })
      || `<span class="thing-design">${icon(symbol[0] === 'r' ? key : symbol)}</span>`;
  }

  function buildingLevels(dialog, source, table) {
    const levels = JSON.parse(table.dataset.levels);
    const current = Number(source.dataset.level);
    const titles = {
      metalPerHour: t('gameplay.levels.metalPerHour'), crystalPerHour: t('gameplay.levels.crystalPerHour'),
      deuteriumPerHour: t('gameplay.levels.deuteriumPerHour'), energyDemand: t('gameplay.levels.energyDemand'),
      energySupply: t('gameplay.levels.energySupply'), fusionFuelPerHour: t('gameplay.levels.fusionFuelPerHour'),
      storage: t('gameplay.levels.storage'), fields: t('gameplay.levels.fields'), slots: t('gameplay.levels.slots'),
      depotPerHour: t('gameplay.levels.depotPerHour'), speedMultiplier: t('gameplay.levels.speedMultiplier'),
      range: t('gameplay.levels.range'), cooldownSeconds: t('gameplay.levels.cooldownSeconds'),
      recoveryPercent: t('gameplay.levels.recoveryPercent')
    };
    const effects = Object.keys(titles).filter(key => levels.some(row => row.effects?.[key] != null));
    const value = (key, n) => {
      if (n == null) return '—';
      if (key === 'cooldownSeconds') return formatDuration(n);
      if (key === 'speedMultiplier') return '×' + n.toLocaleString(language);
      if (key === 'recoveryPercent') return n.toLocaleString(language) + '%';
      return formatNumber(n);
    };
    const actions = [
      ['previous', t('gameplay.levels.previous'), '[data-demolish]'],
      ['current', t('gameplay.levels.current'), '[data-output]'],
      ['next', t('gameplay.levels.next'), '[data-build]']
    ];
    const rows = levels.map(({ level, cost, seconds, effects: values }) => {
      const [state, label, selector] = actions[level - current + 1] || [];
      const button = selector && $(selector, source);
      const action = button ? `<button type="button" class="secondary compact-button" data-level-action="${state}" aria-label="${escapeHtml(button.getAttribute('aria-label') || label)}">${button.innerHTML}</button>` : '';
      return `<tr${state ? ` data-step="${state}"` : ''}><th scope="row">${level}${label ? ` <small>${escapeHtml(label)}</small>` : ''}</th>
        <td>${level ? costList(cost) : '—'}</td><td>${seconds ? escapeHtml(formatDuration(seconds)) : '—'}</td>
        ${effects.map(key => `<td>${escapeHtml(value(key, values?.[key]))}</td>`).join('')}<td>${action}</td></tr>`;
    });
    const headings = [t('gameplay.levels.level'), t('gameplay.levels.cost'), t('gameplay.levels.time'), ...effects.map(key => titles[key]), t('gameplay.levels.actions')];
    dialog.classList.add('building-window');
    dialog.insertAdjacentHTML('beforeend', `<h3 id="levels-heading">${escapeHtml(t('gameplay.levels.title'))}</h3>
      <div class="level-scroll" tabindex="0" role="region" aria-labelledby="levels-heading"><table>
      <thead><tr>${headings.map(title => `<th scope="col">${escapeHtml(title)}</th>`).join('')}</tr></thead>
      <tbody>${rows.join('')}</tbody></table></div><p class="field-hint">${escapeHtml(t('gameplay.levels.potential'))}</p>`);
    const observer = new MutationObserver(sync);
    function sync() {
      for (const [state, , selector] of actions) {
        const clone = $(`[data-level-action="${state}"]`, dialog);
        if (!clone) continue;
        const control = $(selector, source);
        clone.disabled = !source.isConnected || !control || control.disabled || control.getAttribute('aria-disabled') === 'true' || control.dataset.pending === 'true';
        clone.onclick = () => {
          if (!source.isConnected || !control.isConnected) return;
          dialog.close();
          control.click();
        };
      }
    }
    sync();
    observer.observe(source, { attributes: true, subtree: true, attributeFilter: ['disabled', 'aria-disabled', 'data-pending'] });
    dialog.addEventListener('close', () => observer.disconnect(), { once: true });
    const area = $('.level-scroll', dialog);
    const row = $('[data-step="current"]', area);
    if (row) area.scrollTop = row.offsetTop - (area.clientHeight - row.offsetHeight) / 2;
  }

  function openThing(button, focusLevels = false) {
    const symbol = button.dataset.thing;
    const source = button.closest('.order-card, li, tr');
    const { level, planetType, moon } = source?.dataset ?? {};
    const portrait = /^[op]-/.test(symbol) && source ? $('.shop-art', source)?.outerHTML : '';
    const facts = source ? $$(THING_FACTS, source).map((node) => node.outerHTML).join('') : '';
    const about = THING_TEXTS[symbol[0]](symbol.slice(2)) || $('.order-about', source ?? document.createElement('p'))?.textContent || '';
    const dialog = document.createElement('dialog');
    dialog.className = 'thing-window';
    dialog.setAttribute('aria-labelledby', 'thing-title');
    dialog.innerHTML = `<div class="dialog-heading"><h2 id="thing-title">${escapeHtml(button.textContent)}</h2><button type="button" class="tool" data-close autofocus aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></div>${portrait || thingPicture(symbol, { level, place: { planetType, isMoon: moon === 'true' } })}${about ? `<p>${escapeHtml(about)}</p>` : ''}${facts ? `<div class="thing-facts">${facts}</div>` : ''}`;
    document.body.append(dialog);
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    openDialog(dialog);
    const levels = symbol.startsWith('b-') && source?.querySelector?.('[data-levels]');
    if (levels) {
      buildingLevels(dialog, source, levels);
      if (focusLevels) $('.level-scroll', dialog).focus();
    }
  }

  document.addEventListener('click', (event) => {
    const button = event.target.closest?.('button[data-thing]');
    if (button) return openThing(button);
    // Keep one keyboard stop and return focus to the same card after closing.
    const image = event.target.closest?.('.order-card > .art, .order-card > .order-icon, .order-card > [data-levels], .unit-tiles > li > :first-child');
    const title = image?.parentElement.querySelector('button.thing-link[data-thing]');
    if (title) {
      title.focus({ preventScroll: true });
      openThing(title, image.hasAttribute('data-levels'));
    }
  });
