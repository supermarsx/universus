
  // --- Waiting times and storage ----------------------------------------------
  // One calculation for the bar, the pages and the tooltips (ECO-010). It runs
  // on from `forecast` in an answer of the server, by the server's own rules.
  // A test of the browser scripts compares the two.

  const STOCKS = ['metal', 'crystal', 'deuterium'];
  const STORAGES = { metal: 'metal_storage', crystal: 'crystal_storage', deuterium: 'deuterium_tank' };
  const HOUR = 3600000;
  /** From here on a storage counts as almost full. */
  const NEARLY_FULL = 90;
  /** Below this, waiting is easier than sending a fleet. */
  const SHORT_WAIT = 600;

  /** What a colony had at the moment `at`, and how that goes on. */
  function outlookOf(planet, resources, at = serverNow()) {
    const { forecast, storageCap, energy, onVacation } = resources;
    const all = (from) => Object.fromEntries(STOCKS.map((name) => [name, numeric(from?.[name])]));
    return {
      planet, at, onVacation: Boolean(onVacation), cap: all(storageCap), energy: Math.max(0, numeric(energy?.net)),
      stock: all(forecast ? forecast.stock : planet), rate: all(forecast ? forecast.perHour : resources.productionPerHour),
      drained: forecast?.drainedPerHour ? all(forecast.drainedPerHour) : null, short: shortageOf(resources)
    };
  }

  /** Hours until the reactor has burned the last deuterium, and slower mines go on. */
  const hoursToDrained = (outlook) => (outlook.drained && outlook.rate.deuterium < 0 ? outlook.stock.deuterium / -outlook.rate.deuterium : Infinity);

  /** The exact stock. Production ends at the storage; loot above it stays. */
  function stockAt(outlook, name, now) {
    const hours = Math.max(0, now - outlook.at) / HOUR;
    const until = hoursToDrained(outlook);
    const change = outlook.rate[name] * Math.min(hours, until) + (hours > until ? outlook.drained[name] * (hours - until) : 0);
    const have = outlook.stock[name];
    if (change <= 0) return Math.max(0, have + change);
    return outlook.cap[name] > 0 ? Math.max(have, Math.min(outlook.cap[name], have + change)) : have + change;
  }

  /** Whole seconds from `now` until `amount` is there, or Infinity. */
  function secondsUntil(outlook, name, amount, now) {
    if (Math.floor(stockAt(outlook, name, now)) >= amount) return 0;
    if (outlook.rate[name] <= 0 || (outlook.cap[name] > 0 && amount > outlook.cap[name])) return Infinity;
    const need = amount - outlook.stock[name];
    const until = hoursToDrained(outlook);
    const early = outlook.rate[name] * until;
    const hours = need <= early ? need / outlook.rate[name] : until + (need - early) / outlook.drained[name];
    return Math.max(0, Math.ceil(hours * 3600 - (now - outlook.at) / 1000 - 1e-6));
  }

  const capacityOf = (level) => 5000 * Math.floor(2.5 * Math.exp(20 * level / 33));
  /** The lowest level of a storage that holds this much. */
  function levelFor(amount) {
    let level = 0;
    while (capacityOf(level) < amount) level += 1;
    return level;
  }

  /** Everything that waiting does not solve, the most important first. */
  function blockers(cost, missing, outlook) {
    const names = Object.keys(missing);
    const energy = numeric(cost.energy) - outlook.energy;
    const isTooBig = (name) => outlook.cap[name] > 0 && numeric(cost[name]) > outlook.cap[name];
    return [
      ...(energy > 0 ? [{ why: 'energy', amount: energy }] : []),
      ...(names.length && outlook.onVacation ? [{ why: 'vacation' }] : []),
      ...names.filter(isTooBig).map((name) => ({ why: 'storage', name, level: levelFor(numeric(cost[name])) })),
      ...(outlook.onVacation ? [] : names.filter((name) => outlook.rate[name] <= 0).map((name) => ({ why: 'none', name })))
    ];
  }

  /**
   * When a colony can pay a price. `missing` is what is short now. Then either
   * `seconds` until all of it is there and `last`, what comes last, or `why`
   * waiting does not help: `energy`, `vacation`, `storage` with `name` and
   * `level`, `none` (not produced) with `name`, or `used_up`.
   */
  function waitFor(cost, outlook, now = serverNow()) {
    const missing = {};
    STOCKS.forEach((name) => {
      const short = Math.ceil(numeric(cost[name])) - Math.floor(stockAt(outlook, name, now));
      if (numeric(cost[name]) > 0 && short > 0) missing[name] = short;
    });
    const names = Object.keys(missing);
    const [reason] = blockers(cost, missing, outlook);
    if (reason) return { missing, ...reason };
    if (!names.length) return { missing, seconds: 0 };
    const times = names.map((name) => [name, secondsUntil(outlook, name, numeric(cost[name]), now)]);
    const [last, seconds] = times.reduce((latest, next) => (next[1] > latest[1] ? next : latest));
    // What is there now may be burned by then.
    if (STOCKS.some((name) => Math.floor(stockAt(outlook, name, now + seconds * 1000)) < numeric(cost[name]))) return { missing, why: 'used_up' };
    return { missing, seconds, last };
  }

  /** How full a storage is and what happens next: `full` or `empty` in so many seconds, `lost` an hour. */
  function storageState(outlook, name, now = serverNow()) {
    const amount = stockAt(outlook, name, now);
    const cap = outlook.cap[name];
    const rate = outlook.rate[name];
    const isFull = cap > 0 && amount >= cap;
    const percent = cap > 0 ? Math.floor(amount / cap * 100) : 0;
    const full = !isFull && rate > 0 && cap > 0 ? secondsUntil(outlook, name, cap, now) : Infinity;
    const empty = rate < 0 && amount > 0 ? Math.ceil(amount / -rate * 3600) : Infinity;
    return { amount, cap, percent, isFull, isNear: !isFull && percent >= NEARLY_FULL, full, empty, lost: isFull && rate > 0 ? Math.floor(rate) : 0 };
  }

  /** Every colony whose figures some answer had, by its number. */
  const outlooks = new Map();
  /** Takes the figures from an answer with all colonies. A colony that is gone is forgotten. */
  function learnColonies(planets) {
    const known = new Set(planets.map((planet) => String(planet.id)));
    [...outlooks.keys()].filter((key) => !known.has(key)).forEach((key) => outlooks.delete(key));
    planets.forEach((planet) => {
      if (planet.resources) outlooks.set(String(planet.id), outlookOf(planet, planet.resources));
      else if (outlooks.has(String(planet.id))) outlooks.get(String(planet.id)).planet = planet;
    });
  }
  const learnColony = (planet, resources) => outlooks.set(String(planet.id), outlookOf(planet, resources));

  // --- The same in words ---

  const hourMinute = new Intl.DateTimeFormat(language, { hour: 'numeric', minute: '2-digit' });
  const dayMonth = new Intl.DateTimeFormat(language, { weekday: 'short', day: 'numeric', month: 'short' });
  const nearDay = new Intl.RelativeTimeFormat(language, { numeric: 'auto' });
  /** "today 18:40", "tomorrow 03:10", "Sat, Jan 3 03:10", by the clock of the player. */
  function dayTime(time) {
    // The next full minute, so that nobody comes too early.
    const date = new Date(Math.ceil(time / 60000) * 60000);
    const midnight = (value) => new Date(value.getFullYear(), value.getMonth(), value.getDate()).getTime();
    const days = Math.round((midnight(date) - midnight(new Date(serverNow()))) / (24 * HOUR));
    return t('forecast.day_time', { day: days < 2 ? nearDay.format(days, 'day') : dayMonth.format(date), time: hourMinute.format(date) });
  }
  /** Without seconds from an hour on. */
  function waitText(seconds) {
    if (seconds < 3600) return formatDuration(seconds);
    const minutes = Math.ceil(seconds / 60);
    return formatDuration(minutes * 60).split(' ').slice(0, minutes < 1440 ? 2 : 3).join(' ');
  }
  const timesOf = (seconds) => ({ time: waitText(seconds), at: dayTime(serverNow() + seconds * 1000) });

  /** Why waiting does not help. */
  function noWaitText(wait, isMoon) {
    if (wait.why === 'energy') return t('forecast.energy_short', { amount: wait.amount });
    if (isMoon) return t('forecast.moon');
    return {
      vacation: () => t('gameplay.production.vacation'), used_up: () => t('forecast.used_up'),
      none: () => {
        const names = wait.names ?? [wait.name];
        // In some languages the name begins the sentence.
        const text = t('forecast.not_produced', { count: names.length, name: listFormat.format(names.map((name) => resourceName(name))) });
        return text.charAt(0).toLocaleUpperCase(language) + text.slice(1);
      },
      storage: () => t('forecast.too_small', { name: buildingName(STORAGES[wait.name]), level: wait.level })
    }[wait.why]();
  }

  function storageNeed(cost, stock) {
    if (!cost || !stock || stock.moon) return '';
    const outlook = outlookFor(stock);
    return outlook ? storageBadge(blockers(cost, waitFor(cost, outlook).missing, outlook), cost, outlook.cap) : '';
  }

  function storageBadge(reasons, cost, cap) {
    const stores = reasons.filter(reason => reason.why === 'storage');
    if (!stores.length) return '';
    const title = t('forecast.storage_small');
    const rows = stores.map(({ name, level }) => [
      buildingName(STORAGES[name]), `${formatNumber(cap[name])} → ${formatNumber(cost[name])} · ${t('gameplay.build_level', { level })}`, 'warn'
    ]);
    const tip = tipCard({ icon: 'storage', title, text: t('gameplay.production.storage') + ' → ' + t('gameplay.levels.cost'), rows });
    const label = [title, ...rows.map(([name, value]) => name + ' ' + value)].join(' · ');
    return `<button type="button" class="tip-word need-badge storage-need" aria-label="${escapeHtml(label)}"${tip}><span class="need-count">${icon('storage')}<bdi>${stores.length}</bdi></span></button>`;
  }

  /** The same in two or three words, for the mark. */
  function noWaitName(wait, isMoon) {
    if (wait.why === 'energy') return t('forecast.energy_low');
    if (wait.why === 'storage') return t('forecast.storage_small');
    return isMoon || wait.why === 'vacation' ? t('forecast.no_wait') : t('forecast.not_enough', { name: resourceName(wait.name ?? 'deuterium') });
  }
  const noWaitIcon = (wait, isMoon) => (wait.why === 'storage' ? `b-${STORAGES[wait.name]}` : wait.why === 'energy' ? 'energy' : isMoon ? 'moons' : wait.why === 'vacation' ? 'vacation' : wait.name ?? 'deuterium');

  /** All of it, for the tooltip of the mark: when, what is missing, and every reason why waiting does not help. */
  function waitCard({ wait, reasons, cost, cap, isMoon }) {
    const names = Object.keys(wait.missing);
    const idle = reasons.filter((reason) => reason.why === 'none').map((reason) => reason.name);
    const others = reasons.filter((reason) => !['none', 'storage'].includes(reason.why));
    const rows = [
      ...(wait.why ? [] : [[t('tooltips.enough'), dayTime(serverNow() + wait.seconds * 1000), 'total']]),
      ...reasons.filter((reason) => reason.why === 'storage').map(({ name, level }) => [buildingName(STORAGES[name]), t('forecast.holds', { amount: cap[name], level }), 'warn']),
      ...names.map((name) => [RESOURCE_LABELS[name](), `${formatNumber(cost[name])} (${t('shell.cost.missing', { amount: wait.missing[name] })})`, 'danger'])
    ];
    const last = names.length > 1 && wait.last ? `${t('forecast.last', { name: resourceName(wait.last) })} ` : '';
    return {
      icon: wait.why ? noWaitIcon(wait, isMoon) : 'wait', title: wait.why ? noWaitName(wait, isMoon) : t('forecast.enough_in', { time: waitText(wait.seconds) }),
      // A storage that is too small has a row of its own.
      text: [...others.map((reason) => noWaitText(reason, isMoon)), ...(idle.length ? [noWaitText({ why: 'none', names: idle }, isMoon)] : [])].join(' '), rows, note: wait.why ? '' : `${last}${t('forecast.current_rate')}`
    };
  }

  function storageText(state) {
    if (state.isFull) return state.lost ? t('forecast.full_lost', { amount: state.lost }) : t('forecast.full');
    if (state.full < Infinity) return t('forecast.full_in', timesOf(state.full));
    if (state.empty < Infinity) return t('forecast.empty_in', timesOf(state.empty));
    return t('forecast.steady');
  }

  /** Another colony that has all of `missing` now, the nearest first. */
  function helperFor(missing, to, now = serverNow()) {
    const far = (planet) => Math.abs(planet.galaxy - to.galaxy) * 10000 + Math.abs(planet.system - to.system) * 20 + Math.abs(planet.position - to.position);
    return [...outlooks.values()]
      .filter((other) => (to.isMoon || String(other.planet.id) !== String(to.id)) && Object.entries(missing).every(([name, amount]) => stockAt(other, name, now) >= amount))
      .sort((a, b) => far(a.planet) - far(b.planet))[0]?.planet ?? null;
  }

  /** What shortens the wait: links with a fixed `key`, because amounts change while one points at them. */
  function shortcuts(wait, to) {
    const ways = [];
    if (wait.why === 'storage') ways.push({ key: `raise-${wait.name}`, icon: 'buildings', href: `/buildings?for=${STORAGES[wait.name]}`, label: t('forecast.raise', { name: buildingName(STORAGES[wait.name]) }) });
    if (wait.why === 'energy' || !Object.keys(wait.missing).length || wait.seconds < SHORT_WAIT) return ways;
    const helper = helperFor(wait.missing, to);
    if (helper) {
      const cargo = Object.entries(wait.missing).map(([name, amount]) => `&${name}=${amount}`).join('');
      ways.push({ key: `send-${helper.id}`, icon: 'm-transport', href: `/fleet?mission=transport&from=planet-${id(helper.id)}&to=${placeKey(to)}${to.isMoon ? '&kind=moon' : ''}${cargo}`, label: t('forecast.send', { name: helper.name }) });
    }
    return ways;
  }

  // --- On the pages ---

  /** A small sign with two or three words at most. All the rest is in its tooltip. */
  const waitMark = (tip, name = '') => `<button type="button" class="tip-word wait-mark"${name ? ` id="${escapeHtml(name)}"` : ''} data-mark${tipLive(tip)} hidden></button>`;

  /** `icons` and `text` are seen, `label` is spoken. Without a label there is nothing to say. */
  function drawMark(mark, { icons = [], text = '', label = '' }) {
    const signs = icons.join(' ');
    if (mark.dataset.signs !== signs) {
      mark.dataset.signs = signs;
      mark.innerHTML = `${icons.map((name) => icon(name)).join('')}<span data-text></span>`;
    }
    setText($('[data-text]', mark), text);
    // An empty name, because the button of the order is described by it even while it is hidden.
    if (mark.getAttribute('aria-label') !== label) mark.setAttribute('aria-label', label);
    if (mark.hidden !== !label) mark.hidden = !label;
  }

  /**
   * The mark for a price: how long until it can be paid, or why waiting does not
   * help. Empty while all is there. `stock` is from `stockOf`; `units` says how
   * many the stock pays for, for something of which several can be ordered.
   */
  const priceLine = (cost, stock, units = null, key = '') => `<div class="order-line order-block"><span class="order-caption">${escapeHtml(t('gameplay.missing_requirements'))}</span><span data-order-block hidden></span></div><div class="order-wait" data-wait="${escapeHtml(JSON.stringify({ cost, stock, units }))}"><div class="order-prices order-short" hidden><span class="order-caption" data-order-short></span><div data-deficit></div></div><div data-storage-needs hidden></div><span class="order-caption wait-caption" aria-hidden="true">${escapeHtml(t('forecast.enough_in', { time: '' }).trim())}</span>${waitMark('wait', key && `wait-${key}`)}<span class="wait-ways" data-ways hidden></span></div>`;

  /** What each line shows now, for its tooltip. */
  const waits = new WeakMap();

  const setText = (node, text) => {
    if (node.textContent !== text) node.textContent = text;
    if (node.hidden !== !text) node.hidden = !text;
  };

  /** A moon has what its answer said: nothing is produced there. */
  const outlookFor = (stock) => (stock.moon
    ? { planet: { ...stock.moon, isMoon: true }, at: serverNow(), onVacation: false, cap: { metal: 0, crystal: 0, deuterium: 0 }, energy: Infinity, stock, rate: { metal: 0, crystal: 0, deuterium: 0 }, drained: null }
    : outlooks.get(String(stock.planet)));

  // A line keeps its source data until a refreshed catalogue changes it.
  // Never cache the colony outlook, order quantity or current affordability.
  const waitInputs = new WeakMap();
  function drawWait(line) {
    const raw = line.dataset.wait;
    let input = waitInputs.get(line);
    if (input?.raw !== raw) {
      input = { raw, ...JSON.parse(raw) };
      waitInputs.set(line, input);
    }
    const { cost, stock, units } = input;
    // Older gateways only send the raw stock for the other colonies.
    const outlook = outlookFor(stock) ?? outlookOf(stock.place ?? stock, {});
    const now = serverNow();
    // Use the live field even after browser restoration or an autofill. Keep
    // the one-unit price forecast visible until a valid amount is entered.
    const quantity = units ? Number($('.unit-form input', line.closest('.order-card')).value) : 1;
    const blocked = units && (outlook.onVacation ? t('refusals.on_vacation') : unitBlock(units, quantity));
    const count = units ? (blocked ? 1 : quantity) : Math.max(1, numeric(line.dataset.count));
    const whole = Object.fromEntries(Object.entries(cost).map(([name, amount]) => [name, numeric(amount) * count]));
    const wait = waitFor(whole, outlook, now);
    const present = Object.fromEntries(STOCKS.map((name) => [name, Math.floor(stockAt(outlook, name, now))]));
    const most = units && !outlook.onVacation ? mostUnits(cost, present, units) : 0;
    const isShort = wait.seconds !== 0;
    const isMoon = Boolean(stock.moon);
    const reasons = blockers(whole, wait.missing, outlook);
    waits.set(line, isShort ? { wait, reasons: reasons.length || !wait.why ? reasons : [wait], cost: whole, cap: outlook.cap, isMoon } : null);
    line.classList.toggle('is-stuck', Boolean(wait.why));
    const card = line.closest('.order-card');
    let status = $('[data-queue-busy]', card)?.dataset.orderLabel || blocked || '';
    if (units && blocked && !units.reason && !outlook.onVacation) {
      if (units.silo && Math.max(1, quantity) * units.silo.perUnit > units.silo.free) status = t('forecast.silo');
      else if (!quantity) status = '';
    }
    setText($('[data-order-block]', card), status);
    const deficit = $('[data-deficit]', line);
    const missing = missingAmounts(wait);
    drawDeficit(line, deficit, missing);
    const needs = $('[data-storage-needs]', line);
    const badge = storageBadge(reasons, whole, outlook.cap);
    if (needs && needs.dataset.shown !== badge) {
      needs.dataset.shown = badge;
      needs.innerHTML = badge ? requirementList([], { storage: badge }) : '';
      needs.hidden = !badge;
    }
    const mark = $('[data-mark]', line);
    if (!isShort) drawMark(mark, {});
    else if (wait.why) {
      const label = [...new Set((reasons.length ? reasons : [wait]).filter(reason => reason.why !== 'storage').map(reason => noWaitName(reason, isMoon)))].join(' · ');
      drawMark(mark, { icons: ['warning'], text: label, label });
    }
    else {
      const time = waitText(wait.seconds);
      drawMark(mark, { icons: ['wait'], text: time, label: t('forecast.enough_in', { time }) });
    }
    const ways = isShort ? shortcuts(wait, outlook.planet) : [];
    const storage = $('.art [data-storage-way]', card);
    if (storage) drawWays(storage, ways.filter(way => way.key.startsWith('raise-')));
    drawWays($('[data-ways]', line), storage ? ways.filter(way => !way.key.startsWith('raise-')) : ways);
    const shortfall = orderShortfall(wait, missing);
    const canDefer = !units && !outlook.onVacation &&
      !reasons.some(reason => reason.why === 'energy' || reason.why === 'storage');
    describeOrder(line, mark, blocked || shortfall, canDefer);
    drawPrice(line, cost, { ...present, energy: outlook.energy });
    if (units) drawMost(line, most, outlook.onVacation ? t('refusals.on_vacation') : unitBlock(units, 1));
  }

  /** Show the whole order's exact shortfall, including free energy when required. */
  function missingAmounts(wait) {
    const missing = { ...wait.missing };
    if (wait.why === 'energy') missing.energy = Math.ceil(wait.amount);
    return missing;
  }

  function orderShortfall(wait, missing = missingAmounts(wait)) {
    return Object.keys(missing).length ? t('forecast.missing', { amounts: amountsText(missing) }) : '';
  }

  /** The mark gives the time and the line gives the amount, also when reached by keyboard. */
  function describeOrder(line, mark, reason, canDefer = false) {
    const card = line.closest('.order-card');
    const button = $('.order-action :is([data-build], [data-research], [type="submit"])', card);
    if (!button) return;
    const note = $('[data-shortfall]', card);
    const payment = canDefer && button.dataset.payLater;
    const covered = payment === 'covered';
    const risk = payment === 'risk' || (payment === 'check' && reason);
    const message = covered ? t('gameplay.buildings.payment_covered')
      : risk ? t('gameplay.buildings.payment_warning') : '';
    const description = covered ? message : [reason, message].filter(Boolean).join(' ');
    if (note.textContent !== description) note.textContent = description;
    if (mark.id && !note.id) {
      note.id = `${mark.id}-missing`;
      const known = (button.getAttribute('aria-describedby') || '').split(' ').filter(Boolean);
      button.setAttribute('aria-describedby', [...new Set([...known, mark.id, note.id])].join(' '));
    }
    // A stock update cannot cancel a queue restriction or a command in flight.
    if (button.dataset.pending === 'true' || button.hasAttribute('data-queue-busy')) return;
    const refusal = payment ? '' : reason;
    if ((button.dataset.tip ?? '') !== (message || refusal) ||
        (button.getAttribute('aria-disabled') === 'true') !== Boolean(refusal)) {
      refuse(button, refusal);
      if (message) button.dataset.tip = message;
    }
    button.toggleAttribute('data-payment-warning', Boolean(risk));
    const showCovered = covered && Boolean(reason);
    if (showCovered || button.hasAttribute('data-payment-covered')) {
      button.toggleAttribute('data-payment-covered', showCovered);
      note.classList.toggle('sr-only', !showCovered);
    }
  }

  /** Recheck at activation too. A reactor can burn fuel between two clock ticks. */
  function readyToOrder(button, quantity = 1) {
    const line = $('[data-wait]', button.closest('.order-card'));
    line.dataset.count = quantity;
    drawWait(line);
    return button.dataset.pending !== 'true' && button.getAttribute('aria-disabled') !== 'true';
  }

  function drawWays(target, ways) {
    const key = ways.map((way) => `${way.key} ${way.label}`).join('\n');
    if (target.dataset.shown !== key) {
      target.dataset.shown = key;
      target.innerHTML = ways.map((way) => `<a class="wait-way" href="${escapeHtml(way.href)}" aria-label="${escapeHtml(way.label)}"${tipText(way.label)}>${icon(way.icon)}</a>`).join('');
    }
    if (target.hidden !== !ways.length) target.hidden = !ways.length;
    if (!ways.length) return;
    $$('a', target).forEach((link, index) => { if (link.getAttribute('href') !== ways[index].href) link.setAttribute('href', ways[index].href); });
  }

  // The lists share costList's markup. Rebuild only when resources enter
  // or leave a list. A tick must not discard the images or a focused price.
  const deficitValues = new WeakMap();
  const priceValues = new WeakMap();
  const sameResources = (names, previous) => previous &&
    names.length === Object.keys(previous).length && names.every(name => Object.hasOwn(previous, name));

  function drawDeficit(line, deficit, missing) {
    const previous = deficitValues.get(deficit);
    const names = Object.keys(missing);
    if (sameResources(names, previous)) {
      for (const name of names) {
        if (previous[name] !== missing[name]) {
          // A deficit has no warning icon or note after the amount.
          $(`.resource-${name}`, deficit).lastChild.textContent = formatNumber(missing[name]);
        }
      }
    } else {
      deficit.innerHTML = names.length ? costList(missing) : '';
      deficit.parentElement.hidden = !names.length;
      setText($('[data-order-short]', line), names.length ? t('forecast.resources_short') : '');
    }
    deficitValues.set(deficit, missing);
  }

  function drawPrice(line, cost, present) {
    const list = $('.cost', line.closest('.order-pay'));
    if (!list) return;
    const previous = priceValues.get(list);
    const missing = {};
    for (const name of Object.keys(RESOURCE_LABELS)) {
      const amount = numeric(cost[name]);
      const short = amount - numeric(present[name]);
      if (amount > 0 && short > 0) missing[name] = Math.ceil(short);
    }
    const names = Object.keys(missing);
    if (previous?.cost === cost && sameResources(names, previous.missing)) {
      for (const name of names) {
        if (previous.missing[name] === missing[name]) continue;
        const item = $(`.resource-${name}.is-short`, list);
        const note = t('shell.cost.missing', { amount: missing[name] });
        item.dataset.tip = RESOURCE_LABELS[name]() + ' · ' + note;
        item.lastElementChild.firstChild.data = note;
      }
    } else {
      // Keep the separate energy control, including its open tooltip.
      $$('li:not(.energy-mark)', list).forEach(item => item.remove());
      list.insertAdjacentHTML('afterbegin', costList(cost, present).replace(/^<ul[^>]*>|<\/ul>$/g, ''));
    }
    priceValues.set(list, { cost, missing });
  }

  /** The form beside it: how many can be ordered, and why none. */
  function drawMost(line, most, blocked) {
    const form = $('.unit-form', line.closest('.order-card'));
    const button = form && $('[data-most]', form);
    const why = most ? '' : blocked || t('tooltips.unit_short');
    if (button) showUnitMax(button, unitName(form.dataset.unit), most, why);
  }

  /** One storage of a colony, live. */
  const storageLine = (planetId, name) => `<div class="storage-line resource-${name}" data-storage="${name}" data-of="${escapeHtml(planetId)}"><span class="storage-name">${icon(name)}<span>${escapeHtml(RESOURCE_LABELS[name]())}</span></span><strong data-percent></strong><progress max="100" value="0" aria-hidden="true"></progress><small><span data-text></span>${waitMark('storage')}</small></div>`;

  /** The tooltip of a storage that fills up. */
  function storageCard(node) {
    const { of, storage: name } = node.dataset;
    const outlook = outlooks.get(of);
    if (!outlook) return null;
    const state = storageState(outlook, name);
    return {
      icon: name, title: RESOURCE_LABELS[name](), note: t('forecast.current_rate'),
      rows: [
        ...(state.full < Infinity ? [[t('shell.resource.full'), inTime(state.full), 'total']] : []),
        [t('tooltips.stock'), formatNumber(Math.floor(state.amount))], [t('gameplay.production.storage'), formatNumber(state.cap)]
      ]
    };
  }

  /** A storage that is nearly full or runs empty means a loss, so that is said in full. */
  function drawStorage(node) {
    const outlook = outlooks.get(node.dataset.of);
    if (!outlook) return;
    const state = storageState(outlook, node.dataset.storage);
    const isCalm = !state.isNear && !state.isFull && state.full < Infinity;
    node.classList.toggle('is-near', state.isNear);
    node.classList.toggle('is-full', state.isFull);
    const percent = $('[data-percent]', node);
    const sign = `${state.isFull || state.isNear ? icon('warning') : ''}${escapeHtml(percentText(state.percent))}`;
    if (percent.dataset.shown !== sign) {
      percent.dataset.shown = sign;
      percent.innerHTML = sign;
    }
    $('progress', node).value = Math.min(100, state.percent);
    setText($('small > [data-text]', node), isCalm ? '' : storageText(state));
    const time = isCalm ? waitText(state.full) : '';
    drawMark($('[data-mark]', node), isCalm ? { icons: ['wait'], text: time, label: `${RESOURCE_LABELS[node.dataset.storage]()}: ${t('forecast.full_after')} ${time}` } : {});
  }

  /** All colonies, the storage that is full first on top. Nothing if the figures of the others are not known. */
  function coloniesTable(planets) {
    const known = planets.filter((planet) => outlooks.has(String(planet.id)));
    if (planets.length < 2 || known.length < planets.length) return '';
    const soonest = (planet) => Math.min(...STOCKS.map((name) => {
      const state = storageState(outlooks.get(String(planet.id)), name);
      return state.isFull && state.lost ? 0 : state.full;
    }));
    const order = new Map(known.map((planet) => [planet, soonest(planet)]));
    const rows = [...known].sort((a, b) => (order.get(a) === order.get(b) ? 0 : order.get(a) - order.get(b)));
    return `<section class="panel"><h2>${escapeHtml(t('forecast.colonies'))}</h2>${dataTable({
      caption: t('forecast.colonies_caption'), rows, empty: '', columns: [
        { label: t('forecast.colony'), html: (planet) => `<span dir="auto">${escapeHtml(planet.name)}</span> ${place(planet)} ${energyMark(planet)}` },
        ...STOCKS.map((name) => ({ label: RESOURCE_LABELS[name](), html: (planet) => storageLine(planet.id, name) }))
      ]
    })}<p class="field-hint">${escapeHtml(t('forecast.current_rate'))}</p></section>`;
  }

  /** Brings every waiting time and storage of the page up to date. Nothing is announced: a screen reader reads it when asked. */
  function drawForecasts(root = document) {
    $$('[data-wait]', root).forEach(drawWait);
    $$('[data-storage]', root).forEach(drawStorage);
    $$('[data-including-queue]', root).forEach(node => {
      const wait = Math.max(0, Math.ceil((numeric(node.dataset.includingQueue) - serverNow()) / 1000));
      setText(node, formatDuration(wait + numeric(node.dataset.work)));
    });
    $$('[data-queue-tail]', root).forEach(node => {
      const wait = Math.max(0, Math.ceil((numeric(node.dataset.queueTail) - serverNow()) / 1000));
      if (!wait) { node.hidden = true; return; }
      const [delay, total] = $$('strong', node);
      setText(delay, formatDuration(wait));
      setText(total, formatDuration(wait + numeric(node.dataset.work)));
    });
    if (showOrderEndTime()) {
      $$('[data-finish-seconds]', root).forEach(node => {
        const { finishSeconds, finishUntil } = node.dataset;
        const text = orderFinishText(finishSeconds, finishUntil);
        if (node.textContent !== text) node.textContent = text;
      });
    }
  }
  function startForecasts() {
    window.setInterval(() => { if (document.visibilityState === 'visible') drawForecasts(); }, 1000);
    // Timers sleep in a hidden tab; the figures must be right the moment it is seen.
    document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'visible') drawForecasts(); });
  }

  /** `?for=metal_storage` leads to that card, once. */
  function showWanted(root) {
    const wanted = query().get('for');
    if (!wanted || root.dataset.shownFor === wanted) return;
    root.dataset.shownFor = wanted;
    const card = $$('[data-card]', root).find((item) => item.dataset.card === ruleKey(wanted));
    if (!card) return;
    card.tabIndex = -1;
    card.focus({ preventScroll: true });
    card.scrollIntoView({ block: 'center' });
  }
