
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
      drained: forecast?.drainedPerHour ? all(forecast.drainedPerHour) : null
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
    const energy = numeric(cost.energy) - outlook.energy;
    if (energy > 0) return { missing, why: 'energy', amount: energy };
    if (!names.length) return { missing, seconds: 0 };
    if (outlook.onVacation) return { missing, why: 'vacation' };
    const tooBig = names.find((name) => outlook.cap[name] > 0 && numeric(cost[name]) > outlook.cap[name]);
    if (tooBig) return { missing, why: 'storage', name: tooBig, level: levelFor(numeric(cost[tooBig])) };
    const never = names.find((name) => outlook.rate[name] <= 0);
    if (never) return { missing, why: 'none', name: never };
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
      vacation: () => t('gameplay.production.vacation'), used_up: () => t('forecast.used_up'), none: () => t('forecast.not_produced', { name: resourceName(wait.name) }),
      storage: () => t('forecast.too_small', { name: buildingName(STORAGES[wait.name]), level: wait.level })
    }[wait.why]();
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
    if (wait.why === 'storage') ways.push({ key: `raise-${wait.name}`, href: `/buildings?for=${STORAGES[wait.name]}`, label: t('forecast.raise', { name: buildingName(STORAGES[wait.name]) }) });
    if (wait.why === 'energy' || !Object.keys(wait.missing).length || wait.seconds < SHORT_WAIT) return ways;
    const helper = helperFor(wait.missing, to);
    if (helper) {
      const cargo = Object.entries(wait.missing).map(([name, amount]) => `&${name}=${amount}`).join('');
      ways.push({ key: `send-${helper.id}`, href: `/fleet?mission=transport&from=planet-${id(helper.id)}&to=${placeKey(to)}${to.isMoon ? '&kind=moon' : ''}${cargo}`, label: t('forecast.send', { name: helper.name }) });
    }
    return ways;
  }

  // --- On the pages ---

  /**
   * The line beside a price: how long until it can be paid. Empty while all is
   * there. `stock` is from `stockOf`; `units` says how many the stock pays for,
   * for something of which several can be ordered.
   */
  const priceLine = (cost, stock, units = null) => `<div class="order-wait" data-wait="${escapeHtml(JSON.stringify({ cost, stock, units }))}" hidden><p class="wait-time">${icon('clock')}${icon('check')}<span data-text></span></p><p class="wait-missing" data-missing></p><p class="wait-ways" data-ways></p></div>`;

  const setText = (node, text) => {
    if (node.textContent !== text) node.textContent = text;
    node.hidden = !text;
  };

  /** A moon has what its answer said: nothing is produced there. */
  const outlookFor = (stock) => (stock.moon
    ? { planet: { ...stock.moon, isMoon: true }, at: serverNow(), onVacation: false, cap: { metal: 0, crystal: 0, deuterium: 0 }, energy: Infinity, stock, rate: { metal: 0, crystal: 0, deuterium: 0 }, drained: null }
    : outlooks.get(String(stock.planet)));

  function drawWait(line) {
    const { cost, stock, units } = JSON.parse(line.dataset.wait);
    const outlook = outlookFor(stock);
    if (!outlook) return;
    const now = serverNow();
    const count = Math.max(1, numeric(line.dataset.count));
    const whole = Object.fromEntries(Object.entries(cost).map(([name, amount]) => [name, numeric(amount) * count]));
    const wait = waitFor(whole, outlook, now);
    const present = Object.fromEntries(STOCKS.map((name) => [name, Math.floor(stockAt(outlook, name, now))]));
    const most = units ? mostUnits({ ...cost, ...units }, present, units.held, units.space ?? Infinity) : 0;
    const isShort = wait.seconds !== 0;
    const isMoon = Boolean(stock.moon);
    const amounts = Object.keys(wait.missing).length ? t('forecast.missing', { amounts: amountsText(wait.missing) }) : '';
    const last = Object.keys(wait.missing).length > 1 && wait.last ? ` ${t('forecast.last', { name: resourceName(wait.last) })}` : '';
    line.hidden = !isShort && !most;
    line.classList.toggle('is-stuck', Boolean(wait.why));
    line.classList.toggle('is-ready', !isShort);
    setText($('[data-text]', line), !isShort ? (most ? t('forecast.can_build', { amount: most }) : '') : wait.why ? noWaitText(wait, isMoon) : t('forecast.enough_in', timesOf(wait.seconds)));
    setText($('[data-missing]', line), amounts + last);
    drawWays($('[data-ways]', line), isShort ? shortcuts(wait, outlook.planet) : []);
    drawPrice(line, cost, { ...present, energy: outlook.energy });
    if (units) drawMost(line, most, cost, present);
    else $('.order-action [data-build], .order-action [data-research]', line.closest('.order-card'))?.classList.toggle('secondary', isShort);
  }

  function drawWays(target, ways) {
    const key = ways.map((way) => `${way.key} ${way.label}`).join('\n');
    if (target.dataset.shown !== key) {
      target.dataset.shown = key;
      target.innerHTML = ways.map((way) => `<a href="${escapeHtml(way.href)}" dir="auto">${escapeHtml(way.label)}</a>`).join('');
    }
    target.hidden = !ways.length;
    $$('a', target).forEach((link, index) => { if (link.getAttribute('href') !== ways[index].href) link.setAttribute('href', ways[index].href); });
  }

  /** Marks in the price what is missing now. */
  function drawPrice(line, cost, present) {
    const list = $('.order-price .cost', line.parentElement);
    const html = list && costList(cost, present);
    if (!list || list.dataset.shown === html) return;
    list.outerHTML = html;
    $('.order-price .cost', line.parentElement).dataset.shown = html;
  }

  /** The form beside it: how many can be ordered, and why none. */
  function drawMost(line, most, cost, present) {
    const form = $('.unit-form', line.closest('.order-card'));
    const button = form && $('[data-most]', form);
    if (!button || button.dataset.most === String(most)) return;
    button.dataset.most = most;
    button.textContent = t('gameplay.most', { amount: formatCompact(most) });
    button.setAttribute('aria-label', t('gameplay.most_named', { name: unitName(form.dataset.unit), amount: most }));
    const why = most ? '' : t(affordable(cost, present) ? 'tooltips.unit_limit' : 'tooltips.unit_short');
    refuse(button, why);
    if (most && formatCompact(most) !== formatNumber(most)) button.dataset.tip = formatNumber(most);
    const order = $('[type="submit"]', form);
    if (order.dataset.pending !== 'true') refuse(order, why);
  }

  /** One storage of a colony, live. */
  const storageLine = (planetId, name) => `<div class="storage-line resource-${name}" data-storage="${name}" data-of="${escapeHtml(planetId)}"><span class="storage-name">${icon(name)}<span>${escapeHtml(RESOURCE_LABELS[name]())}</span></span><strong data-percent></strong><progress max="100" value="0" aria-hidden="true"></progress><small data-text></small></div>`;

  /** The table has less room: the end of the same sentence is in the tooltip. */
  function drawStorage(node) {
    const outlook = outlooks.get(node.dataset.of);
    if (!outlook) return;
    const state = storageState(outlook, node.dataset.storage);
    node.classList.toggle('is-near', state.isNear);
    node.classList.toggle('is-full', state.isFull);
    const percent = $('[data-percent]', node);
    const sign = `${state.isFull || state.isNear ? icon('warning') : ''}${escapeHtml(percentText(state.percent))}`;
    if (percent.dataset.shown !== sign) {
      percent.dataset.shown = sign;
      percent.innerHTML = sign;
    }
    $('progress', node).value = Math.min(100, state.percent);
    setText($('[data-text]', node), storageText(state));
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
        { label: t('forecast.colony'), html: (planet) => `<span dir="auto">${escapeHtml(planet.name)}</span> ${place(planet)}` },
        ...STOCKS.map((name) => ({ label: RESOURCE_LABELS[name](), html: (planet) => storageLine(planet.id, name) }))
      ]
    })}<p class="field-hint">${escapeHtml(t('forecast.current_rate'))}</p></section>`;
  }

  /** Brings every waiting time and storage of the page up to date. Nothing is announced: a screen reader reads it when asked. */
  function drawForecasts(root = document) {
    $$('[data-wait]', root).forEach(drawWait);
    $$('[data-storage]', root).forEach(drawStorage);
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
