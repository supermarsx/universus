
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

  function openThing(button) {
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
  }

  document.addEventListener('click', (event) => {
    const button = event.target.closest?.('button[data-thing]');
    if (button) return openThing(button);
    // Keep one keyboard stop and return focus to the same card after closing.
    const image = event.target.closest?.('.order-card > .art, .order-card > .order-icon, .unit-tiles > li > :first-child');
    const title = image?.parentElement.querySelector('button.thing-link[data-thing]');
    if (title) {
      title.focus({ preventScroll: true });
      openThing(title);
    }
  });
