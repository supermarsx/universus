  // --- Components -----------------------------------------------------------
  // Functions that return HTML take plain text and escape it themselves.
  // The page /dev/components (development only) shows each of them.

  const icon = (name) => {
    const key = escapeHtml(name);
    const line = `<use href="${escapeHtml(meta('icons'))}#${key}"/>`;
    const src = typeof art === 'undefined' ? '' : art.resourceUrl(name);
    return src
      ? `<span class="icon i-${key} resource-picture" aria-hidden="true"><svg focusable="false">${line}</svg><img src="${src}" alt="" width="128" height="128" decoding="async" data-picture></span>`
      : `<svg class="icon i-${key}" aria-hidden="true" focusable="false">${line}</svg>`;
  };

  /** `tone`: good, warn, danger or nothing. */
  const statusChip = (text, tone = '') => `<span class="status-chip ${escapeHtml(tone)}">${escapeHtml(text)}</span>`;
  const BOT_MARK = ' [BOT]';
  /**
   * The name of a player as HTML. The server ends the names of computer
   * players with a mark; here it becomes a chip that everybody sees. Use this
   * wherever another player is named.
   */
  function playerName(name) {
    const text = String(name ?? '');
    const isBot = text.endsWith(BOT_MARK);
    return `<bdi>${escapeHtml(isBot ? text.slice(0, -BOT_MARK.length) : text)}</bdi>${isBot ? botChip() : ''}`;
  }
  // Names often are links, which cannot hold a button: so the chip can only be
  // pointed at, and its explanation is read out with it.
  const botChip = () => ` <span class="bot-chip"${tipText(t('shell.bot_about'))}>${escapeHtml(t('shell.bot'))}<span class="sr-only">. ${escapeHtml(t('shell.bot_about'))}</span></span>`;
  /** A text that may name players: their marks become chips as well. */
  const markBots = (text) => escapeHtml(text).replaceAll(BOT_MARK, botChip());
  const emptyState = (text) => `<div class="empty-state compact">${escapeHtml(text)}</div>`;

  /** The picture of a planet or moon, or an icon if there is none. The name stands beside it. */
  function globe(place) {
    const clock = typeof daytime === 'undefined' ? '' : daytime.globeClock(place);
    return `<span class="globe" data-globe${clock}>${pictures.html(place, 'iconUrl', { width: 40, height: 40, small: 'globe64Url' }) || icon('overview')}</span>`;
  }
  /** What kind of world a place is. The server says it, from the archetype that also makes the picture (IMG-037). */
  const worldName = (place) => (place?.worldKind ? t(`gameplay.world.${place.worldKind}`) : '');
  const worldTip = (place) => tipText(worldName(place));
  const worldCard = (place) => ({
    icon: 'overview', title: worldName(place), text: t(`gameplay.world_about.${place.worldKind}`),
    note: place.worldKind === 'moon' ? '' : t('gameplay.overview.type_note')
  });
  // `error` events of images do not bubble, but they can be captured.
  document.addEventListener('error', (event) => {
    if (event.target.matches?.('[data-globe] img')) event.target.parentElement.innerHTML = icon('overview');
  }, true);

  const RESOURCE_LABELS = {
    metal: () => t('shell.resource.metal'),
    crystal: () => t('shell.resource.crystal'),
    deuterium: () => t('shell.resource.deuterium'),
    energy: () => t('shell.resource.energy'),
    darkMatter: () => t('shell.resource.dark_matter')
  };

  /** A price, for example `{ metal: 60, crystal: 15 }`. With `stock`, amounts that are missing are marked. `more` is HTML of further items. */
  function costList(cost, stock = null, more = '') {
    const items = Object.entries(RESOURCE_LABELS).filter(([name]) => numeric(cost[name]) > 0).map(([name, label]) => {
      const missing = stock ? numeric(cost[name]) - numeric(stock[name]) : 0;
      const note = missing > 0 ? `<span class="sr-only">${escapeHtml(t('shell.cost.missing', { amount: Math.ceil(missing) }))}</span>` : '';
      return `<li class="resource-${name}${missing > 0 ? ' is-short' : ''}"${missing > 0 ? ' tabindex="0"' + tipText(label() + ' · ' + t('shell.cost.missing', { amount: Math.ceil(missing) })) : ''}>${icon(name)}<span class="sr-only">${escapeHtml(label())}</span>${formatNumber(cost[name])}${missing > 0 ? icon('warning') : ''}${note}</li>`;
    });
    return `<ul class="cost">${items.join('')}${more}</ul>`;
  }

  /**
   * One order. `remaining` and `total` are seconds; a waiting order has none.
   * `action` is HTML, usually a small button. Call `startCountdowns(root)` once
   * the item is in the page.
   */
  function queueItem({ order, title, detail = '', remaining = null, total = 0, action = '', estimate = '' }) {
    const running = remaining !== null;
    const orbit = `<svg class="orbit" viewBox="0 0 40 40" aria-hidden="true"><circle cx="20" cy="20" r="16"/>${running ? '<circle class="done" cx="20" cy="20" r="16" pathLength="100" stroke-dasharray="0 100"/>' : ''}<circle class="body" cx="20" cy="20" r="4"/></svg>`;
    const time = running
      ? `<time class="queue-time" data-ends="${serverNow() + numeric(remaining) * 1000}" data-total="${numeric(total)}">${escapeHtml(formatDuration(remaining))}</time>`
      : `<span class="queue-time">${escapeHtml(t('shell.queue.waiting'))}</span>`;
    return `<li class="queue-item${running ? '' : ' is-waiting'}">${queuePortrait(order, orbit)}<span class="queue-text"><strong>${escapeHtml(title)}</strong><small>${escapeHtml(detail)}</small></span>${estimate}<span>${time}${action}</span></li>`;
  }
  function queuePortrait(order, fallback = '') {
    if (!order || typeof art === 'undefined') return fallback;
    const key = ruleKey(order.buildingType ?? order.techId ?? order.shipType ?? order.itemType ?? order.item);
    const picture = art.html(key, { size: 64, level: numeric(order.levelTarget ?? order.amount) });
    if (!picture) return fallback;
    return `<span class="queue-portrait" aria-hidden="true">${picture}${fallback}</span>`;
  }
  const queueList = (items) => `<ol class="queue">${items.map(queueItem).join('')}</ol>`;

  /** Counts down every `[data-ends]` in `root`. `onEnd` is called once when one ends. */
  function startCountdowns(root, onEnd = () => {}) {
    window.clearInterval(root._countdown);
    let ended = false;
    // The moment itself is in the tooltip.
    $$('[data-ends]:not([data-tip-live])', root).forEach((node) => { node.dataset.tipLive = 'end'; if (!node.closest('a, button')) node.tabIndex = 0; });
    const tick = () => {
      const nodes = $$('[data-ends]', root);
      if (!root.isConnected || !nodes.length || signedOut) return window.clearInterval(root._countdown);
      nodes.forEach((node) => {
        const now = serverNow();
        const period = numeric(node.dataset.unitPeriod);
        if (period > 0 && numeric(node.dataset.ends) <= now) {
          const end = numeric(node.dataset.batchEnd);
          const intervals = Math.max(0, Math.ceil((end - now) / period) - 1);
          node.dataset.ends = String(end - intervals * period);
        }
        const remaining = Math.max(0, Math.ceil((numeric(node.dataset.ends) - now) / 1000));
        const total = Math.max(numeric(node.dataset.total), remaining, 1);
        node.textContent = remaining ? formatDuration(remaining) : t('shell.queue.finishing');
        $('.orbit .done', node.closest('.queue-item') || node)?.setAttribute('stroke-dasharray', `${(1 - remaining / total) * 100} 100`);
        const flight = node.dataset.total && node.closest('.movement[data-fleet]');
        if (flight) {
          const progress = $('.movement-route progress', flight);
          if (progress) progress.value = 100 * (1 - remaining / total);
        }
        if (!remaining && !ended) { ended = true; onEnd(); }
      });
    };
    root._countdown = window.setInterval(tick, 1000);
    tick();
  }

  /**
   * A table. `columns`: `{ label, value, html, number, about }`, where
   * `value(row)` gives text or `html(row)` gives HTML. The first column names
   * the row. `about` explains a column in the tooltip of its head.
   * On small screens each row becomes a block without heads, and one sign
   * explains the columns; `scroll: true` keeps the table and scrolls it instead.
   */
  function dataTable({ caption, columns, rows, empty, scroll = false, isOwn = () => false }) {
    if (!rows.length) return emptyState(empty);
    const cell = (column, row) => column.html ? column.html(row) : escapeHtml(column.value(row));
    const told = scroll ? [] : columns.filter((column) => column.about);
    const sign = told.length ? ` <span class="columns-about">${tipSign(t('tooltips.about', { name: caption }), tipCard({ rows: told.map((column) => [column.label, column.about, 'words']) }))}</span>` : '';
    const table = `<table${scroll ? '' : ' class="stack"'}><caption>${escapeHtml(caption)}${sign}</caption><thead><tr>${columns.map((column) => `<th scope="col"${column.number ? ' class="number"' : ''}>${column.about ? `${tipWord(escapeHtml(column.label), tipText(column.about))}${scroll ? '' : `<span class="stack-label">${escapeHtml(column.label)}</span>`}` : escapeHtml(column.label)}</th>`).join('')}</tr></thead><tbody>${rows.map((row) => `<tr${isOwn(row) ? ' class="is-own"' : ''}>${columns.map((column, index) => index
      ? `<td data-label="${escapeHtml(column.label)}"${column.number ? ' class="number"' : ''}>${cell(column, row)}</td>`
      : `<th scope="row">${cell(column, row)}</th>`).join('')}</tr>`).join('')}</tbody></table>`;
    return scroll ? `<div class="table-scroll" tabindex="0" role="region" aria-label="${escapeHtml(caption)}">${table}</div>` : table;
  }

  // Give fast views time to replace their placeholders and decode visible
  // artwork. Never wait indefinitely for an API response or a lazy image.
  let activeFade;
  function crossfade(change, area = 'page') {
    const root = document.documentElement;
    if (!document.startViewTransition || root?.dataset.motion !== 'full' || document.hidden) return change();
    activeFade?.skipTransition();
    root.dataset.crossfade = area;
    const transition = document.startViewTransition(async () => {
      const loaded = change();
      const ready = async () => {
        await loaded;
        const images = document.querySelectorAll('#main img:not([loading="lazy"])');
        await Promise.allSettled(Array.from(images, image => image.decode()));
      };
      let timeout;
      try {
        await Promise.race([ready(), new Promise(resolve => { timeout = setTimeout(resolve, 250); })]);
      } finally {
        clearTimeout(timeout);
      }
    });
    activeFade = transition;
    // Superseded navigations reject ready even when the DOM update succeeds.
    transition.ready.catch(() => {});
    const clear = () => {
      if (transition !== activeFade) return;
      delete root.dataset.crossfade;
      activeFade = null;
    };
    transition.finished.then(clear, clear);
    return transition.updateCallbackDone;
  }

  /** Tabs whose buttons have `role="tab"` and `aria-controls`. Arrow keys move between them. */
  function wireTabs(list, onChange = () => {}) {
    const tabs = $$('[role="tab"]', list);
    const select = (tab, focus) => {
      if (tab.getAttribute('aria-selected') === 'true') {
        if (focus) tab.focus();
        return;
      }
      crossfade(() => {
        if (list.isConnected === false) return;
        tabs.forEach((item) => {
          const chosen = item === tab;
          item.setAttribute('aria-selected', String(chosen));
          item.tabIndex = chosen ? 0 : -1;
          const panel = document.getElementById(item.getAttribute('aria-controls'));
          if (panel) panel.hidden = !chosen;
        });
        // All tabs may share one panel, as the channels of the chat do.
        const shown = document.getElementById(tab.getAttribute('aria-controls'));
        if (shown) shown.hidden = false;
        if (focus) tab.focus();
        return onChange(tab);
      }, 'panel');
    };
    tabs.forEach((tab, index) => {
      tab.tabIndex = tab.getAttribute('aria-selected') === 'true' ? 0 : -1;
      tab.addEventListener('click', () => select(tab, false));
      tab.addEventListener('keydown', (event) => {
        const next = { ArrowRight: index + 1, ArrowLeft: index - 1, Home: 0, End: tabs.length - 1 }[event.key];
        if (next === undefined) return;
        event.preventDefault();
        select(tabs[(next + tabs.length) % tabs.length], true);
      });
    });
    // On a phone the chosen tab may lie outside the row, which scrolls.
    const chosen = tabs.find((tab) => tab.tabIndex === 0);
    if (chosen) list.scrollLeft += Math.max(0, chosen.getBoundingClientRect().right - list.getBoundingClientRect().right);
  }

  /** Opens a `<dialog>`. The browser keeps the focus inside, closes it with Escape and returns the focus. */
  function openDialog(dialog) {
    if (!dialog.dataset.wired) {
      dialog.dataset.wired = 'true';
      dialog.addEventListener('click', (event) => {
        if (event.target === dialog || event.target.closest('[data-close]')) dialog.close();
      });
    }
    // Live news can write the view again meanwhile, and then the browser has no
    // button left to give the focus back to.
    const opener = document.activeElement;
    const view = opener?.closest('[data-view]');
    const place = view && describeFocus(view, opener);
    if (place) dialog.addEventListener('close', () => {
      if (opener.isConnected) return;
      view._focus = place;
      restoreFocus(view);
    }, { once: true });
    dialog.showModal();
  }

  /**
   * Asks before something that cannot be undone. Resolves to true or false.
   * `confirm` names the action ("Recall fleet"), not "OK".
   */
  function confirmAction({ title, text, confirm, danger = false, remember = null }) {
    return new Promise((resolve) => {
      const dialog = document.createElement('dialog');
      dialog.setAttribute('aria-labelledby', 'confirm-title');
      dialog.setAttribute('aria-describedby', 'confirm-text');
      dialog.innerHTML = `<h2 id="confirm-title">${escapeHtml(title)}</h2><p id="confirm-text">${escapeHtml(text)}</p>${remember ? `<label><input type="checkbox" data-remember> ${escapeHtml(remember.label)}</label>` : ''}<div class="dialog-actions"><button type="button" class="secondary" data-close autofocus>${escapeHtml(t('shell.cancel'))}</button><button type="button" class="${danger ? 'danger' : ''}" data-confirm>${escapeHtml(confirm)}</button></div>`;
      document.body.append(dialog);
      let confirmed = false;
      $('[data-confirm]', dialog).addEventListener('click', () => {
        if (remember) remember.checked = $('[data-remember]', dialog).checked;
        confirmed = true;
        dialog.close();
      });
      dialog.addEventListener('close', () => { dialog.remove(); resolve(confirmed); }, { once: true });
      openDialog(dialog);
    });
  }

  const NOTICE_ICONS = { good: 'check', warn: 'warning', danger: 'error', info: 'info' };

  /**
   * The messages lie over the page, so that none of them moves a button away
   * under a finger. They stand at the lower edge, the newest nearest to it, and
   * at the upper one while they would cover what has the focus.
   */
  const notices = (() => {
    /** More than this many are folded into one line; only one is shown where there is little room. */
    const MOST_SHOWN = 3;
    const MOST_KEPT = 8;
    // All three from `start`: loading this script touches nothing yet.
    let region = null;
    let narrow = null;
    let more = null;
    const all = () => (region ? $$('.notice', region) : []);
    let isOpen = false;
    let sequence = 0;
    let pointer = null;
    /** What else stands in their corner, see `keepClear`. */
    let taken = { height: 0, isHigh: false };
    /** These go before good news, also where only one is shown. */
    const isGrave = (notice) => notice.matches('.danger, .warn');

    const meets = (box, x, y, right = x, bottom = y) => x < box.right && right > box.left && y < box.bottom && bottom > box.top;
    /** Whether they lie over the control in use, or, for a new one, over the place where the pointer is. */
    function covers(withPointer) {
      const box = region.getBoundingClientRect();
      const node = document.activeElement;
      if (node && node !== document.body && !region.contains(node) && !node.contains(region)) {
        const at = node.getBoundingClientRect();
        // The contents get the focus as a whole after a change of page.
        if (at.height < window.innerHeight / 2 && meets(box, at.left, at.top, at.right, at.bottom)) return true;
      }
      return Boolean(withPointer && pointer && meets(box, ...pointer));
    }
    function findPlace(withPointer = false) {
      if (region.contains(document.activeElement) || !all().length) return;
      const wasHigh = region.classList.contains('is-high');
      if (!covers(withPointer)) return;
      region.classList.toggle('is-high', !wasHigh);
      // Covered at both edges: the page moves, as it does for the keyboard.
      if (covers(withPointer)) region.classList.toggle('is-high', wasHigh);
    }

    /** The end of the page can be scrolled free of them. That room goes only when nobody sees it go. */
    function makeRoom() {
      const page = document.documentElement;
      const height = (all().length ? Math.ceil(region.getBoundingClientRect().height) + 16 : 0) + taken.height;
      const now = numeric(parseFloat(page.style.getPropertyValue('--notice-room')));
      const below = page.scrollHeight - page.clientHeight - window.scrollY;
      page.style.setProperty('--notice-room', `${Math.max(height, now - Math.max(0, Math.floor(below)))}px`);
    }

    function draw() {
      const shown = all();
      const most = narrow.matches ? 1 : MOST_SHOWN;
      if (shown.length <= most) isOpen = false;
      // Hover can put a new notice first in the DOM. A failure still needs
      // to be visible, even where only one message fits.
      const priority = (notice) => notice.matches('.danger') ? 2 : isGrave(notice) ? 1 : 0;
      const first = [...shown].sort((a, b) => priority(b) - priority(a) || b.arrival - a.arrival).slice(0, most);
      if (shown.some((notice) => notice.contains(document.activeElement) && !first.includes(notice))) isOpen = true;
      shown.forEach((notice) => { notice.hidden = !isOpen && !first.includes(notice); });
      const folded = shown.filter((notice) => notice.hidden).length;
      more.textContent = t('shell.notice.more', { count: folded });
      if (folded) region.prepend(more); else more.remove();
      if (!shown.length) region.classList.toggle('is-high', taken.isHigh);
      makeRoom();
    }

    function add(notice) {
      notice.arrival = ++sequence;
      const old = all().filter((other) => other.dataset.notice === notice.dataset.notice);
      old.forEach((other) => other.remove());
      // Under a pointer that is on its way to one of them, none of them moves.
      if (region.matches(':hover') && all().length) all()[0].before(notice); else region.append(notice);
      // Losses and refusals wait for the player, however many there are.
      const spare = all().filter((other) => !isGrave(other));
      if (all().length > MOST_KEPT) spare[0]?.remove();
      draw();
      findPlace(true);
      // The list can already be scrolled on a short screen. Scroll only that
      // list, leaving the page and the keyboard focus where the player put them.
      if (notice.matches('.danger') && !region.contains(document.activeElement)) {
        const box = region.getBoundingClientRect();
        const at = notice.getBoundingClientRect();
        if (at.top < box.top || at.bottom > box.bottom) region.scrollTop += at.top - box.top;
      }
    }

    function remove(notice) {
      const hadFocus = notice.contains(document.activeElement);
      notice.remove();
      if (!region) return;
      draw();
      if (hadFocus) $('#content')?.focus({ preventScroll: true });
    }

    /** Takes away those whose id `isMeant`. */
    const drop = (isMeant) => all().filter((notice) => isMeant(notice.dataset.notice)).forEach(remove);

    /**
     * Something else stands in the corner: `height` px of it at the lower edge
     * stay free, and with `isHigh` the notices go to the upper one. It counts
     * until the next call.
     */
    function keepClear({ height = 0, isHigh = false } = {}) {
      if (!region) return;
      taken = { height, isHigh };
      region.style.setProperty('--notice-clear', `${height}px`);
      region.classList.toggle('is-high', isHigh);
      makeRoom();
      findPlace();
    }

    /** Above the keyboard of a phone, which lies over the page. */
    function followKeyboard() {
      const seen = window.visualViewport;
      if (!seen) return;
      const hidden = window.innerHeight - seen.height - seen.offsetTop;
      const isKeyboard = seen.scale < 1.05 && hidden > 120;
      region.style.setProperty('--notice-keyboard', isKeyboard ? `${Math.round(hidden)}px` : '0px');
      region.classList.toggle('is-over-keyboard', isKeyboard);
    }

    /** Good news goes by itself, but not while it is folded, in use, or nobody looks. */
    const STEP = 500;
    function passTime() {
      if (document.hidden || region.matches(':hover') || region.contains(document.activeElement)) return;
      all().filter((notice) => notice.timeLeft && !notice.hidden).forEach((notice) => {
        notice.timeLeft -= STEP;
        if (notice.timeLeft <= 0) whenReleased(() => { if (notice.isConnected) remove(notice); });
      });
    }

    /** Before anything is told. A page without a place for notices shows none. */
    function start() {
      region = $('#notices');
      if (!region) return;
      narrow = window.matchMedia('(max-width: 24rem), (max-height: 30rem)');
      more = document.createElement('button');
      more.type = 'button';
      more.className = 'secondary compact-button notices-more';
      more.setAttribute('aria-live', 'off');
      more.addEventListener('click', () => {
        isOpen = true;
        const first = all()[0];
        draw();
        $('[data-dismiss]', first)?.focus({ preventScroll: true });
      });
      document.addEventListener('focusin', () => findPlace());
      ['pointermove', 'pointerdown'].forEach((type) => document.addEventListener(type, ({ clientX, clientY }) => { pointer = [clientX, clientY]; }, { capture: true, passive: true }));
      narrow.addEventListener('change', draw);
      ['resize', 'scroll'].forEach((type) => window.visualViewport?.addEventListener(type, followKeyboard));
      window.setInterval(passTime, STEP);
    }
    return { add, remove, start, drop, keepClear, isThere: () => region !== null };
  })();

  /**
   * Shows a message over the page until somebody closes it; good news without
   * an `action` goes by itself after some seconds. Another notice with the same
   * `id` or the same text replaces it. `action`: `{ label, run }`. Returns a
   * function that removes the notice.
   */
  function notify({ tone = 'info', title = '', text, id = text, action = null }) {
    if (!notices.isThere()) return () => {};
    const notice = document.createElement('div');
    notice.className = `notice ${tone}`;
    notice.dataset.notice = id;
    // An alarm interrupts; everything else waits its turn.
    if (tone === 'danger') {
      notice.setAttribute('role', 'alert');
      notice.setAttribute('aria-atomic', 'true');
      // A timeout can leave the result unknown. Keep the specific reason
      // below the heading so the player knows whether it is safe to retry.
      if (!title) {
        if (id !== 'order') title = t('shell.notice.error');
        else title = location.pathname === '/buildings' ? t('shell.notice.construction') : t('shell.notice.order');
      }
    }
    // The longer it is, the longer it takes to read.
    if (tone === 'good' && !action) notice.timeLeft = 6000 + 60 * text.length;
    notice.innerHTML = `${icon(NOTICE_ICONS[tone] || 'info')}<div>${title ? `<strong>${escapeHtml(title)}</strong>` : ''}<p>${escapeHtml(text)}</p>${action ? `<button type="button" class="secondary compact-button notice-action">${escapeHtml(action.label)}</button>` : ''}</div><button type="button" class="tool" data-dismiss aria-label="${escapeHtml(t('shell.notice.dismiss'))}">${icon('close')}</button>`;
    let isGone = false;
    const remove = () => {
      isGone = true;
      notices.remove(notice);
    };
    $('[data-dismiss]', notice).addEventListener('click', remove);
    $('.notice-action', notice)?.addEventListener('click', () => { remove(); action.run(); });
    // Not between a finger and its button.
    whenReleased(() => { if (!isGone) notices.add(notice); });
    return remove;
  }

  /** The least time to react before a session ends (WCAG 2.2.1). */
  const SESSION_WARNING = 120000;

  /**
   * Warns once before a session ends, and takes the warning back when the end
   * has moved. `endsAt` gives the end in milliseconds of the server, or 0 if it
   * is not known; `action` is the way to go on, as for `notify`.
   */
  function watchSession(endsAt, action = null) {
    let shown = null;
    const check = () => {
      const end = endsAt();
      const left = end - serverNow();
      const isDue = end > 0 && left > 0 && left <= SESSION_WARNING;
      if (isDue && !shown) {
        const time = new Intl.DateTimeFormat(language, { timeStyle: 'short' }).format(end);
        shown = notify({ tone: 'warn', id: 'session', title: t('shell.session.ending.title'), text: t('shell.session.ending.text', { time }), action });
      } else if (!isDue && shown) {
        shown();
        shown = null;
      }
    };
    const timer = window.setInterval(check, 5000);
    // Timers of a page in the background are slow or stand still.
    document.addEventListener('visibilitychange', check);
    signedOutHandlers.add(() => window.clearInterval(timer));
    check();
  }

  /** I18-007: the time by which the game goes, in UTC like in mails and reports. */
  function startServerClock() {
    const bottom = $('.player-bottom, .public .site-footer');
    if (bottom) {
      if (typeof homeworld !== 'undefined') homeworld.statusClock();
      // Include the tabs, safe area and any extra lines after zoom or font loading.
      const reserve = () => document.documentElement.style.setProperty('--player-bottom', `${bottom.offsetHeight}px`);
      reserve();
      if (window.ResizeObserver) new ResizeObserver(reserve).observe(bottom, { box: 'border-box' });
      else window.addEventListener('resize', reserve);
    }
    const format = new Intl.DateTimeFormat(language, { timeStyle: 'medium', timeZone: 'UTC' });
    const draw = (node) => { node.textContent = `${format.format(serverNow())} UTC`; };
    $$('[data-server-clock]').forEach((node) => {
      draw(node);
      window.setInterval(draw, 1000, node);
    });
  }

  /** Ties an error to its field, or clears it when `message` is empty. */
  function fieldError(input, message) {
    const node = document.getElementById(`${input.id}-error`);
    input.toggleAttribute('aria-invalid', false);
    if (message) {
      input.setAttribute('aria-invalid', 'true');
      formRefused(input);
    }
    if (node) { node.textContent = message || ''; node.hidden = !message; }
  }

  function fieldProblem(input) {
    const { validity } = input;
    if (validity.valid) return '';
    if (validity.valueMissing) return t(input.type === 'checkbox' ? 'shell.field.tick' : 'shell.field.required');
    if (validity.tooShort) return t('shell.field.too_short', { min: input.minLength });
    if (validity.typeMismatch && input.type === 'email') return t('shell.field.email');
    return t('shell.field.format');
  }

  /** Checks the enabled fields of a form, shows every problem and goes to the first. */
  function validateForm(form) {
    const inputs = $$('input:not([type="hidden"]), select, textarea', form).filter((input) => !input.disabled);
    inputs.forEach((input) => fieldError(input, fieldProblem(input)));
    const first = inputs.find((input) => input.hasAttribute('aria-invalid'));
    first?.focus();
    return !first;
  }

  /** Buttons with `aria-expanded` and `aria-controls` that open a `.popover`. */
  function wirePopover(button, onOpen = () => {}) {
    const panel = document.getElementById(button.getAttribute('aria-controls'));
    const set = (open) => {
      button.setAttribute('aria-expanded', String(open));
      panel.hidden = !open;
      if (open) onOpen(panel);
    };
    button.addEventListener('click', () => set(panel.hidden));
    button.parentElement.addEventListener('keydown', (event) => {
      if (event.key !== 'Escape' || panel.hidden) return;
      set(false);
      button.focus();
    });
    document.addEventListener('pointerdown', (event) => {
      if (!panel.hidden && !button.parentElement.contains(event.target)) set(false);
    });
    button.parentElement.addEventListener('focusout', (event) => {
      if (!panel.hidden && event.relatedTarget && !button.parentElement.contains(event.relatedTarget)) set(false);
    });
    return { close: () => set(false) };
  }

