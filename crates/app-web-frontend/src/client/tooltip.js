  // --- Tooltips -------------------------------------------------------------
  // One bubble and one set of listeners for the whole page, however many things
  // explain themselves. An element does it with an attribute from these helpers,
  // which escape what they are given (names of players may hold anything):
  //
  //   tipText('Text')                 a name or a sentence
  //   tipCard({ title, icon, text, rows: [[label, value, tone]], note })
  //                                   `text` may be a list, one thought a line
  //   tipLive('name', key)            the card of `registerTip('name', (key, element) => card)`,
  //                                   made when it opens and again every second
  //   refusal('Reason')               instead of `disabled`: the button can be reached and says why
  //   tipWord(html, tipText('...'))   text that is no link or button
  //   tipSign('About it', tipText('...'))  a small sign beside something
  //
  // Templates of the server write data-tip="{{key}}". A tooltip never holds the
  // only word about something that matters (A11-020 to A11-024).

  const tipText = (text) => (text ? ` data-tip="${escapeHtml(text)}"` : '');
  const tipCard = (card) => ` data-tip-card="${escapeHtml(JSON.stringify(card))}"`;
  const tipLive = (name, key = '') => ` data-tip-live="${escapeHtml(name)}" data-tip-key="${escapeHtml(key)}"`;
  const refusal = (reason) => (reason ? ` aria-disabled="true" data-tip-refused${tipText(reason)}` : '');
  /** The same for an element that is in the page; without a reason it works again. */
  function refuse(element, reason) {
    element.toggleAttribute('data-tip-refused', Boolean(reason));
    if (reason) { element.setAttribute('aria-disabled', 'true'); element.dataset.tip = reason; }
    else { element.removeAttribute('aria-disabled'); delete element.dataset.tip; }
  }
  const tipWord = (html, tip) => (tip ? `<button type="button" class="tip-word"${tip}>${html}</button>` : html);
  const tipSign = (label, tip) => `<button type="button" class="tip-sign" aria-label="${escapeHtml(label)}"${tip}>${icon('info')}</button>`;
  /** A number for a tight place; where it is shortened, the bubble has all of it. */
  const shortNumber = (value) => tipWord(escapeHtml(formatCompact(value)), formatCompact(value) === formatNumber(value) ? '' : tipText(formatNumber(value)));

  const tipMakers = new Map();
  function registerTip(name, make) { tipMakers.set(name, make); }

  const momentFormat = new Intl.DateTimeFormat(language, { dateStyle: 'full', timeStyle: 'long' });
  const serverMomentFormat = new Intl.DateTimeFormat(language, { dateStyle: 'medium', timeStyle: 'medium', timeZone: 'UTC' });
  /** A moment in the time zone of the player, and in that of the server (I18-007). */
  const momentCard = (at) => ({
    icon: 'clock', title: momentFormat.format(at),
    rows: [[t('shell.server_time'), `${serverMomentFormat.format(at)} UTC`]]
  });
  registerTip('end', (_, element) => momentCard(numeric(element.dataset.ends)));

  /** The contents as HTML. Everything in a card is text. */
  function tipHtml({ title = '', icon: symbol = '', portrait = '', text = '', rows = [], note = '' }) {
    // Only named assets from the embedded catalogue can replace the small symbol.
    const picture = portrait && art.html(portrait, { size: 64, lazy: false });
    const head = title ? `<p class="tip-title">${picture || (symbol ? icon(symbol) : '')}<strong dir="auto">${escapeHtml(title)}</strong></p>` : '';
    const list = rows.length ? `<dl>${rows.map(([label, value, tone = '']) => `<div class="${escapeHtml(tone)}"><dt dir="auto">${escapeHtml(label)}</dt><dd dir="auto">${escapeHtml(value)}</dd></div>`).join('')}</dl>` : '';
    const words = [text].flat().filter(Boolean).map((line) => `<p dir="auto">${escapeHtml(line)}</p>`).join('');
    return `${head}${words}${list}${note ? `<p class="tip-note" dir="auto">${escapeHtml(note)}</p>` : ''}`;
  }

  /**
   * Where a bubble goes: above what it explains if there is room, otherwise
   * below, and never over it. `area` is the part of the window that is seen.
   * What does not fit scrolls within `height`.
   */
  function tipPlace(target, size, area, gap = 8) {
    const above = target.top - area.top - 2 * gap;
    const below = area.top + area.height - target.bottom - 2 * gap;
    const isAbove = size.height <= above || (size.height > below && above > below);
    const height = Math.max(0, Math.min(size.height, isAbove ? above : below));
    const middle = (target.left + target.right) / 2;
    const most = area.left + area.width - size.width - gap;
    const left = Math.max(area.left + gap, Math.min(most, middle - size.width / 2));
    return { isAbove, height, left, top: isAbove ? target.top - gap - height : target.bottom + gap, point: Math.max(14, Math.min(size.width - 14, middle - left)) };
  }

  const tips = (() => {
    const TRIGGER = '[data-tip], [data-tip-card], [data-tip-live]';
    /** Controls that do something else when pressed. Everything else shows its bubble. */
    const CONTROL = 'a[href], button:not(.tip-word, .tip-sign, .forecast-badge), input, select, textarea, summary, label';
    const OPEN_AFTER = 400;
    /** From one to its neighbour. */
    const NEXT_AFTER = 60;
    /** Long enough to move from the element onto its bubble. */
    const CLOSE_AFTER = 250;
    const LONG_PRESS = 450;

    let bubble = null;
    let anchor = null;
    let drawn = '';
    let opening = 0;
    let closing = 0;
    let ticking = 0;
    let closedAt = -Infinity;
    /** Closed by Escape or a press: stays closed until the pointer has left it. */
    let dismissed = null;
    let pointer = 'mouse';
    let press = null;
    let swallowsClick = false;

    const gone = new MutationObserver(() => { if (anchor && !anchor.isConnected) hide(); });

    function cardOf(element) {
      const { tip, tipCard: card, tipLive: live, tipKey } = element.dataset;
      if (live !== undefined) return tipMakers.get(live)?.(tipKey ?? '', element) || null;
      if (card !== undefined) return JSON.parse(card);
      return tip ? { text: tip } : null;
    }

    function draw() {
      const card = cardOf(anchor);
      if (!card) return false;
      const html = tipHtml(card);
      if (html !== drawn) {
        drawn = html;
        bubble.firstElementChild.innerHTML = html;
      }
      return true;
    }

    function place() {
      if (!anchor) return;
      const box = anchor.getBoundingClientRect();
      const seen = window.visualViewport;
      const area = seen ? { left: seen.offsetLeft, top: seen.offsetTop, width: seen.width, height: seen.height }
        : { left: 0, top: 0, width: document.documentElement.clientWidth, height: window.innerHeight };
      // Scrolled away, or hidden together with its panel.
      if (!anchor.getClientRects().length || box.bottom < area.top || box.top > area.top + area.height) return hide();
      const body = bubble.firstElementChild;
      body.style.maxHeight = '';
      // Stacked level actions must stay reachable when moving up or down.
      const room = box.left - area.left - 16;
      const beside = anchor.hasAttribute('data-level-action') && room >= 144;
      bubble.classList.toggle('is-beside', beside);
      bubble.style.maxWidth = beside ? `min(22rem, ${room}px)` : '';
      // Rounded up: half a pixel too little would bring a scrollbar.
      const sizeOf = () => ({ width: Math.ceil(bubble.getBoundingClientRect().width), height: Math.ceil(bubble.getBoundingClientRect().height) });
      const whole = sizeOf();
      if (beside) {
        const centre = box.top + box.height / 2;
        const top = Math.max(area.top + 8, Math.min(centre - whole.height / 2, area.top + area.height - whole.height - 8));
        body.style.maxHeight = `${area.height - 18}px`;
        bubble.classList.remove('is-above');
        bubble.style.left = `${box.left - whole.width - 8}px`;
        bubble.style.top = `${top}px`;
        bubble.style.setProperty('--tip-point', `${centre - top}px`);
        return;
      }
      let at = tipPlace(box, whole, area);
      if (at.height < whole.height) {
        body.style.maxHeight = `${at.height - (bubble.offsetHeight - body.offsetHeight)}px`;
        // The scrollbar takes room as well.
        at = tipPlace(box, { ...whole, width: sizeOf().width }, area);
      }
      bubble.classList.toggle('is-above', at.isAbove);
      bubble.style.left = `${at.left}px`;
      bubble.style.top = `${at.top}px`;
      bubble.style.setProperty('--tip-point', `${at.point}px`);
    }

    /** Names what is described, unless the bubble only repeats the name of the element. */
    function describe(isOpen) {
      const others = (anchor.getAttribute('aria-describedby') || '').split(' ').filter((id) => id && id !== 'tip');
      const name = anchor.getAttribute('aria-label') || '';
      if (isOpen && !(anchor.dataset.tip && name.includes(anchor.dataset.tip))) others.push('tip');
      if (others.length) anchor.setAttribute('aria-describedby', others.join(' '));
      else anchor.removeAttribute('aria-describedby');
    }

    function show(element) {
      window.clearTimeout(opening);
      window.clearTimeout(closing);
      if (element === anchor || !element.isConnected) return;
      hide();
      if (!bubble) {
        bubble = document.createElement('div');
        bubble.id = 'tip';
        bubble.className = 'tip';
        bubble.setAttribute('role', 'tooltip');
        // Above every dialog, and cut off by nothing that scrolls.
        bubble.setAttribute('popover', 'manual');
        bubble.innerHTML = '<div class="tip-body"></div>';
      }
      anchor = element;
      if (!draw()) { anchor = null; return; }
      // Everything outside of an open dialog is dead to the pointer. Elsewhere
      // it belongs to the same part of the page for those who jump between them.
      (element.closest('dialog[open]') || element.closest('main, header, footer, nav, aside') || document.body).append(bubble);
      bubble.showPopover?.();
      describe(true);
      place();
      if (!anchor) return;
      gone.observe(document.body, { childList: true, subtree: true });
      ticking = window.setInterval(() => { if (draw()) place(); else hide(); }, 1000);
    }

    /** Leaves nothing behind: what it said may belong to a person who has signed out. */
    function hide() {
      window.clearTimeout(opening);
      window.clearTimeout(closing);
      if (!anchor) return;
      gone.disconnect();
      window.clearInterval(ticking);
      describe(false);
      anchor = null;
      drawn = '';
      bubble.firstElementChild.replaceChildren();
      bubble.remove();
      closedAt = performance.now();
    }

    const triggerOf = (node) => node?.closest?.(TRIGGER) ?? null;
    const isFocused = (element) => element === document.activeElement && element.matches(':focus-visible');

    function leave() {
      window.clearTimeout(opening);
      if (!anchor || isFocused(anchor)) return;
      window.clearTimeout(closing);
      closing = window.setTimeout(hide, CLOSE_AFTER);
    }

    document.addEventListener('pointerover', (event) => {
      if (event.pointerType === 'touch') return;
      if (bubble?.contains(event.target)) return window.clearTimeout(closing);
      const element = triggerOf(event.target);
      if (element !== dismissed) dismissed = null;
      if (!element || dismissed) return leave();
      window.clearTimeout(opening);
      if (element === anchor) return window.clearTimeout(closing);
      const isNext = anchor || performance.now() - closedAt < OPEN_AFTER;
      opening = window.setTimeout(show, isNext ? NEXT_AFTER : OPEN_AFTER, element);
    });
    document.documentElement.addEventListener('pointerleave', (event) => { if (event.pointerType !== 'touch') leave(); });

    // At once, so that a screen reader finds the description with the focus.
    document.addEventListener('focusin', ({ target }) => {
      if (target.matches?.(TRIGGER) && target.matches(':focus-visible')) show(target);
    });
    document.addEventListener('focusout', ({ target }) => { if (target === anchor) hide(); });

    document.addEventListener('pointerdown', (event) => {
      pointer = event.pointerType;
      swallowsClick = false;
      endPress();
      if (bubble?.contains(event.target)) return;
      const element = triggerOf(event.target);
      if (anchor && element !== anchor) hide();
      if (!element?.matches(CONTROL) || element.hasAttribute('data-tip-refused')) return;
      if (pointer !== 'touch') {
        // The order is given; what follows must not be covered.
        hide();
        dismissed = element;
        return;
      }
      press = { x: event.clientX, y: event.clientY, isLong: false };
      press.timer = window.setTimeout(() => { press.isLong = true; swallowsClick = true; show(element); }, LONG_PRESS);
    }, true);
    function endPress() {
      if (press) window.clearTimeout(press.timer);
      press = null;
    }
    document.addEventListener('pointermove', (event) => {
      if (press && !press.isLong && Math.hypot(event.clientX - press.x, event.clientY - press.y) > 10) endPress();
    });
    ['pointerup', 'pointercancel'].forEach((name) => document.addEventListener(name, endPress));
    // The menu of the browser would lie over the bubble.
    document.addEventListener('contextmenu', (event) => { if (press?.isLong) event.preventDefault(); });

    document.addEventListener('click', (event) => {
      const stop = () => { event.preventDefault(); event.stopImmediatePropagation(); };
      // Whatever a browser makes of a long press, until the next touch. A key has no place.
      if (swallowsClick && event.detail !== 0) return stop();
      const refused = event.target.closest?.('[data-tip-refused]');
      // `Enter` in a field presses the button of its form, so that ends here too.
      if (refused) { stop(); return show(refused); }
      const element = triggerOf(event.target);
      if (!element || element.matches(CONTROL)) return;
      if (element === anchor && (event.detail === 0 || pointer === 'touch')) hide();
      else show(element);
    }, true);

    window.addEventListener('keydown', (event) => {
      if (!anchor) return;
      if (event.key === 'Escape') {
        // Only the bubble: a dialog or menu below it takes the next one.
        event.preventDefault();
        event.stopImmediatePropagation();
        dismissed = anchor;
        return hide();
      }
      const body = bubble.firstElementChild;
      const step = { ArrowDown: 40, ArrowUp: -40 }[event.key];
      if (!step || body.scrollHeight <= body.clientHeight || anchor.matches('input, select, textarea, [role="tab"]')) return;
      event.preventDefault();
      body.scrollTop += step;
    }, true);

    let moving = 0;
    const moved = (event) => {
      // A window that changes its size is no node.
      if (!anchor || (event.target.nodeType && bubble.contains(event.target))) return;
      window.cancelAnimationFrame(moving);
      moving = window.requestAnimationFrame(place);
    };
    document.addEventListener('scroll', moved, { capture: true, passive: true });
    window.addEventListener('resize', moved);
    window.visualViewport?.addEventListener('resize', moved);
    window.visualViewport?.addEventListener('scroll', moved);
    // `close` of a dialog does not bubble, but it can be captured.
    document.addEventListener('close', hide, true);
    window.addEventListener('pagehide', hide);
    signedOutHandlers.add(hide);

    /** For a change of page: closes at once and forgets what it said. */
    return { close: hide };
  })();

