
  // --- Gameplay: shared parts -----------------------------------------------

  /** `armorTechnology`, `armor_technology` and `armourTechnology` are one key in the locale files. */
  const ruleKey = (value) => String(value ?? '')
    .replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`)
    .replace(/^armor_/, 'armour_');
  /** A thing the server knows and the locale files do not yet still gets a readable name. */
  const named = (key, value) => (texts[key] ? t(key) : pretty(value));
  const unitName = (value) => named(`gameplay.unit.${ruleKey(value)}`, value);
  const buildingName = (value) => named(`gameplay.building.${ruleKey(value)}`, value);
  const techName = (value) => named(`gameplay.tech.${ruleKey(value)}`, value);
  const missionName = (value) => named(`gameplay.mission.${value}`, value);
  const described = (key) => (texts[key] ? t(key) : '');
  const aboutBuilding = (value) => described(`gameplay.building_about.${ruleKey(value)}`);
  const aboutTech = (value) => described(`gameplay.tech_intro.${ruleKey(value)}`);
  const aboutUnit = (value) => described(`gameplay.unit_intro.${ruleKey(value)}`) || described(`gameplay.unit_about.${ruleKey(value)}`);

  const FLYING = ['small_cargo', 'large_cargo', 'light_fighter', 'heavy_fighter', 'cruiser', 'battleship', 'battlecruiser', 'bomber', 'destroyer', 'deathstar', 'recycler', 'espionage_probe', 'colony_ship', 'salvager', 'surveyor'];
  const DEFENCES = ['rocket_launcher', 'light_laser', 'heavy_laser', 'ion_cannon', 'gauss_cannon', 'plasma_turret', 'small_shield_dome', 'large_shield_dome'];
  const MISSILES = ['anti_ballistic_missile', 'interplanetary_missile'];
  const camel = (key) => key.replace(/_([a-z])/g, (_, letter) => letter.toUpperCase());

  const sum = (values) => Object.values(values || {}).reduce((total, count) => total + numeric(count), 0);
  /** `{ smallCargo: 2 }` with any spelling of the keys, as entries of rule keys above zero. */
  const presentUnits = (units) => Object.entries(units || {}).map(([name, count]) => [ruleKey(name), numeric(count)]).filter(([, count]) => count > 0);
  const place = (at) => `[${numeric(at?.galaxy)}:${numeric(at?.system)}:${numeric(at?.position)}]`;
  const parsePlace = (text) => {
    const [galaxy, system, position] = String(text || '').replace(/[[\]\s]/g, '').split(':').map(Number);
    return [galaxy, system, position].every((part) => Number.isInteger(part) && part > 0) ? { galaxy, system, position } : null;
  };
  const placeKey = (at) => `${at.galaxy}:${at.system}:${at.position}`;
  const galaxyLink = (at) => `<a href="/galaxy?at=${numeric(at.galaxy)}:${numeric(at.system)}:${numeric(at.position)}"${tipLive('place', placeKey(at))}>${place(at)}</a>`;
  const id = (value) => encodeURIComponent(value);
  const query = () => typeof playerPaths === 'undefined' ? new URLSearchParams(window.location.search) : playerPaths.expand().searchParams;
  const moment = (unix) => `<time datetime="${new Date(numeric(unix) * 1000).toISOString()}">${escapeHtml(formatDateTime(numeric(unix) * 1000))}</time>`;
  const clockFormat = new Intl.DateTimeFormat(language, { hour: 'numeric', minute: '2-digit', second: '2-digit' });
  /** The time alone if it is today, otherwise with the date. */
  const shortMoment = (unix) => {
    const date = new Date(numeric(unix) * 1000);
    return date.toDateString() === new Date(serverNow()).toDateString() ? clockFormat.format(date) : formatDateTime(date);
  };
  const send = (path, body = {}) => api(path, { method: 'POST', body: jsonBody(body) });

  /** The chosen colony from a fresh list. Throws a text for the page if there is none. */
  async function chosenPlanet(root) {
    const planets = await api('/api/planets');
    const planet = planets.find((item) => String(item.id) === String(root.dataset.selectedPlanet)) || planets[0];
    if (!planet) throw new Error(t('gameplay.no_colony'));
    root.dataset.selectedPlanet = planet.id;
    learnColonies(planets);
    return { planet, planets };
  }

  /** Loads a page part again a moment after a countdown, when the server has worked on it. */
  const soon = (run) => () => window.setTimeout(run, 1500);

  /** Unit counts as small tiles. */
  const unitTiles = (units, empty) => {
    const present = presentUnits(units);
    if (!present.length) return emptyState(empty);
    return `<ul class="unit-tiles">${present.map(([key, count]) => `<li>${icon(`u-${key}`)}<span>${thingLink(`u-${key}`, unitName(key))}</span><strong>${formatNumber(count)}</strong></li>`).join('')}</ul>`;
  };

  /** What is missing for a building, technology or unit, from the tech tree. */
  const requirementName = (requirement) => (texts[`gameplay.tech.${ruleKey(requirement.id)}`] ? techName(requirement.id) : buildingName(requirement.id));
  const requirementText = (item) => t('gameplay.requirement', { name: requirementName(item), level: numeric(item.level), current: numeric(item.currentLevel) });
  function requirementList(requirements, { onlyMissing = false, storage = '' } = {}) {
    const missing = requirements.filter(item => !item.met);
    const complete = onlyMissing ? '' : requirements.filter(item => item.met).map(item =>
      `<li class="is-met">${icon('check')}<span>${escapeHtml(requirementText(item))}</span></li>`).join('');
    if (!missing.length && !storage) return complete ? `<ul class="requirements">${complete}</ul>` : '';
    const title = t('gameplay.missing_requirements');
    const rows = missing.flatMap(item => {
      const current = numeric(item.currentLevel);
      const level = numeric(item.level);
      const next = texts[`gameplay.tech.${ruleKey(item.id)}`] ? 'gameplay.research_level' : 'gameplay.build_level';
      return [[requirementName(item), `${current} → ${level}`, 'warn'],
        [t(next, { level: current + 1 }), t('gameplay.level_gap') + ' · ' + Math.max(0, level - current)]];
    });
    const text = t('gameplay.levels.current') + ' → ' + t('gameplay.required_level');
    const tip = tipCard({ icon: 'lock', title, text, rows });
    const label = [title, missing.length, ...missing.map(requirementText)].join(' · ');
    const lock = missing.length ? `<button type="button" class="tip-word need-badge" aria-label="${escapeHtml(label)}"${tip}><span class="need-count">${icon('lock')}<bdi>${missing.length}</bdi></span></button>` : '';
    return `<ul class="requirements"><li><span class="order-caption">${escapeHtml(title)}</span>${lock}${storage}</li>${complete}</ul>`;
  }

  let orderEndTime = false;
  let orderDurationMode = 'duration';
  let confirmQueuePayment = true;
  function setOrderTiming(answer) {
    const mode = answer?.ok && answer.value?.orderTimeDisplay;
    orderEndTime = mode ? mode === 'finish' : answer?.ok && answer.value?.orderEndTime === true;
    orderDurationMode = mode === 'both' || mode === 'total' ? mode : 'duration';
    confirmQueuePayment = !answer?.ok || answer.value?.confirmQueuePayment !== false;
  }
  function showOrderEndTime() { return orderEndTime; }

  // The server's queue tail already includes all previous jobs.
  function orderFinishText(seconds, until = 0) {
    return shortMoment(Math.max(serverNow(), numeric(until)) / 1000 + numeric(seconds));
  }

  function orderFinishMarkup(seconds, until) {
    return `<span data-finish-seconds="${numeric(seconds)}" data-finish-until="${numeric(until)}">${escapeHtml(orderFinishText(seconds, until))}</span>`;
  }

  // The tail is an absolute instant. Only the wait shrinks before submission.
  function totalTimeMarkup(seconds, until) {
    const wait = Math.max(0, Math.ceil((until - serverNow()) / 1000));
    return `<span data-including-queue="${until}" data-work="${numeric(seconds)}">${escapeHtml(formatDuration(wait + numeric(seconds)))}</span>`;
  }

  function queueBreakdown(seconds, until) {
    if (orderDurationMode !== 'both') return '';
    const wait = Math.ceil((until - serverNow()) / 1000);
    if (!(wait > 0)) return '';
    return `<span class="order-breakdown" aria-live="off" data-queue-tail="${until}" data-work="${numeric(seconds)}">
      <span>${escapeHtml(t('gameplay.queue_delay'))} <strong>${escapeHtml(formatDuration(wait))}</strong></span>
      <span>${escapeHtml(t('gameplay.with_queue'))} <strong>${escapeHtml(formatDuration(wait + numeric(seconds)))}</strong></span>
    </span>`;
  }

  /** One thing that can be ordered: a building, technology or unit. `units` as in `priceLine`. */
  function orderCard({ symbol, title, about, badge = '', cost = null, stock = null, units = null, seconds = 0, until = 0, targetLevel = 0, body = '', mark = '', forecasts = '', forecastTime = '', action = '', tree = '', locked = false, key = '', level = 0, place = stock?.place ?? null, thing = symbol, portrait = '' }) {
    const panoramic = /^[btu]-/.test(thing);
    if (portrait && !panoramic && !thing.startsWith('o-')) thing = 'p-' + key;
    const picture = portrait || (key ? art.html(key, { level, place, size: panoramic ? 360 : 88, catalogue: panoramic, destination: thing.startsWith('b-') && numeric(level) > 0 ? facilityDestination(key, place) : null }) : '');
    const caption = key => `<span class="order-caption">${escapeHtml(t('gameplay.' + key))}</span>`;
    const endTime = cost && seconds && panoramic && until !== null && showOrderEndTime();
    const totalTime = seconds && until > 0 && !units && orderDurationMode === 'total';
    const timingLabel = totalTime ? 'with_queue' : endTime ? (units ? 'first_finish' : 'finish_time')
      : units ? 'per_unit_time' : thing.startsWith('b-') ? 'build_time' : thing.startsWith('t-') ? 'research_time' : 'duration';
    const breakdown = cost && seconds && until > 0 && !units ? queueBreakdown(seconds, until) : '';
    const duration = cost && (forecastTime || (seconds ? `<span class="order-time">${tipWord(`${icon('clock')}<span class="sr-only">${escapeHtml(t('gameplay.' + timingLabel))}</span>${endTime ? orderFinishMarkup(seconds, until) : totalTime ? totalTimeMarkup(seconds, until) : escapeHtml(formatDuration(seconds))}`, orderTip({ title, symbol, cost, seconds: numeric(seconds), until, planet: stock?.planet ?? null }))}</span>` : ''));
    const waiting = cost && stock && !locked ? priceLine(cost, stock, units, key) : '';
    const payment = cost ? `<div class="order-pay"${targetLevel ? ` data-target-level="${numeric(targetLevel)}" data-duration="${numeric(seconds)}"` : ''}>
      <div class="order-prices">${caption('levels.cost')}${costList(cost, stock, mark)}</div>
      ${waiting}
      ${duration || forecasts ? `<div class="order-line${forecasts ? ' with-forecasts' : ''}">${duration ? caption(timingLabel) + duration + breakdown : ''}${forecasts ? `<div class="order-effects">${caption('effects')}<div class="effect-values">${forecasts}</div></div>` : ''}</div>` : ''}
    </div>` : '';
    return `<li class="order-card${portrait ? ' shop-card' : ''}${locked ? ' is-locked' : ''}${picture ? (panoramic ? ' has-art facility' : ' has-art') : ''}"${key ? ` data-card="${escapeHtml(key)}" data-level="${numeric(level)}"` : ''}${place?.planetType ? ` data-planet-type="${escapeHtml(place.planetType)}"` : ''}${place?.isMoon ? ' data-moon="true"' : ''}>${picture || `<span class="order-icon">${icon(symbol)}</span>`}<div class="order-head"><h3>${thingLink(thing, title)}</h3>${tree ? `<div class="facility-level">${tree}${badge}</div>` : badge}</div>${about ? `<p class="order-about">${escapeHtml(about)}</p>` : ''}${body}${payment}${action ? `<div class="order-action${tree ? ' building-tools' : ''}">${cost && stock && !locked ? '<p class="sr-only" data-shortfall></p>' : ''}${action}</div>` : ''}</li>`;
  }
  // Current level alone determines access. A capped building still works,
  // while a first level waiting in the queue is not yet a facility.
  function facilityDestination(key, place) {
    if (place?.isMoon) {
      const tab = { jump_gate: 'gate', sensor_phalanx: 'phalanx', shipyard: 'units' }[key];
      if (!tab || !place.id) return null;
      return { href: `/moons?moon=${id(place.id)}&tab=${tab}`, label: t('gameplay.moons.' + tab) };
    }
    const route = {
      research_lab: ['/research', 'page.research'], shipyard: ['/shipyard', 'page.shipyard'],
      missile_silo: ['/missiles', 'page.missiles'], alliance_depot: ['/alliance/depot', 'page.alliance.depot']
    }[key];
    return route ? { href: route[0], label: t(route[1]) } : null;
  }

  const levelChip = (level) => `<span class="level-chip">${escapeHtml(t('gameplay.levels.level'))} <b>${escapeHtml(formatNumber(numeric(level)))}</b></span>`;
  /** The level of a building, for the header of a page. `nodes` are those of the tech tree. */
  const levelFact = (nodes, key) => nodes.has(key) && [`b-${key}`, buildingName(key), t('gameplay.level', { level: numeric(nodes.get(key).level) })];
  const ownedChip = (amount) => `<span class="level-chip">${escapeHtml(t('gameplay.owned', { amount: numeric(amount) }))}</span>`;
  const affordable = (cost, stock) => ['metal', 'crystal', 'deuterium'].every((name) => numeric(cost[name]) <= numeric(stock[name]));
  /** Amounts to compare a price with, and where they are. Energy is not paid from a stock. A moon is not in the bar at the top. */
  const stockOf = (at) => ({
    metal: at.metal, crystal: at.crystal, deuterium: at.deuterium, energy: Number.MAX_SAFE_INTEGER, place: at,
    ...(at.planetId === undefined ? { planet: at.id } : { planet: null, moon: { galaxy: at.galaxy, system: at.system, position: at.position } })
  });
  const priceOf = (quote) => ({ metal: quote.metal, crystal: quote.crystal, deuterium: quote.deuterium, energy: quote.energyRequired });

  /** A `queued` order is being worked on; `waiting` and `paused` ones are not. */
  const isRunning = (order) => ['queued', 'processing'].includes(order.status);

  function buildingOrderTitle(order) {
    const values = { name: buildingName(order.buildingType ?? order.itemType), level: numeric(order.levelTarget) };
    return order.isDemolition ? t('gameplay.buildings.demolishing', values) : t('gameplay.to_level', values);
  }

  const cancelButton = (order, name, demolition = false) => `<button type="button" class="secondary compact-button" data-cancel="${escapeHtml(order)}"${demolition ? ' data-cancel-demolition' : ''} aria-label="${escapeHtml(t('gameplay.cancel_named', { name }))}">${escapeHtml(t('gameplay.cancel'))}</button>`;

  /** A panel with the running and waiting orders. */
  function queuePanel({ title, items, empty, limit = 0, bonus = 0, unitOrders = null }) {
    const used = items.length;
    let badge = used ? `<span class="count-badge">${formatNumber(used)}</span>` : '';
    if (Number.isInteger(limit) && limit > 0) {
      const full = used >= limit;
      const hint = [t('shell.queueSlots', { used, limit, free: Math.max(0, limit - used) }),
        bonus > 0 && t('shell.queueBonus', { bonus }), full && t('refusals.building_queue_full', { limit })].filter(Boolean).join(' · ');
      badge = `<button type="button" class="count-badge queue-capacity${full ? ' is-full' : ''}" aria-label="${escapeHtml(hint)}"${tipText(hint)}>
        ${full ? icon('warning') : ''}${formatNumber(used)} / ${formatNumber(limit)}
        <progress aria-hidden="true" max="${limit}" value="${Math.min(used, limit)}"></progress></button>`;
    }
    const timing = unitOrders ? shipyardTiming(unitOrders) : '';
    return `<section class="panel queue-panel"><div class="panel-heading"><h2>${escapeHtml(title)}</h2>${badge}</div>${timing}${items.length ? queueList(items) : emptyState(empty)}</section>`;
  }

  /** What came back from a cancelled order, as text. */
  function refundText(answer) {
    const amounts = [['metal', answer.refundedMetal], ['crystal', answer.refundedCrystal], ['deuterium', answer.refundedDeuterium]]
      .filter(([, amount]) => numeric(amount) > 0)
      .map(([name, amount]) => t('gameplay.amount_of', { amount: numeric(amount), name: resourceName(name) }));
    return amounts.length ? t('gameplay.cancelled_refund', { amounts: listFormat.format(amounts) }) : t('gameplay.cancelled_free');
  }
  const listFormat = new Intl.ListFormat(language, { type: 'conjunction' });

  // Only the first paint needs a loading state. A socket notification can
  // overlap an order response, so only the newest request may draw the board.
  function beginOrders(root) {
    if (!root._orderRequest && root.dataset.loaded !== 'true') loading(root, t('gameplay.loading'));
    const request = root._orderRequest = {};
    return () => root.isConnected && root._orderRequest === request;
  }

  // Keep the live catalogue, including its loaded portraits, in the document.
  // Patch structural elements by stable identity. Interactive fragments whose
  // closures depend on fresh limits are wired again after insertion.
  function patchOrders(parent, incoming) {
    const key = node => node.id || node.dataset.card || node.dataset.build || node.dataset.research || node.classList[0] || node.tagName;
    const available = [...parent.children];
    let cursor = parent.firstElementChild;
    for (const next of [...incoming.children]) {
      const index = available.findIndex(node => node.tagName === next.tagName && key(node) === key(next));
      if (index < 0) {
        parent.insertBefore(next, cursor);
        continue;
      }
      const [old] = available.splice(index, 1);
      if (old !== cursor) parent.insertBefore(old, cursor);
      cursor = old.nextElementSibling;
      const sameArt = next.matches('.art') && old.dataset.art === next.dataset.art &&
        old.querySelector('img')?.getAttribute('src') === next.querySelector('img')?.getAttribute('src') &&
        old.querySelector('.facility-link')?.getAttribute('href') === next.querySelector('.facility-link')?.getAttribute('href');
      if (sameArt || (next.matches('h2, .order-about, .order-head, .order-icon, .order-pay, .fields-panel') && old.isEqualNode(next))) continue;
      const button = next.matches('[data-build], [data-research]');
      if (button || next.matches('.play-top, .queue-panel, [role="tabpanel"], .order-section, .order-grid, .order-card, .order-action, .building-actions')) {
        for (const name of old.getAttributeNames()) {
          if (!next.hasAttribute(name) && name !== 'data-pending') old.removeAttribute(name);
        }
        for (const attr of next.attributes) {
          if (old.getAttribute(attr.name) !== attr.value) old.setAttribute(attr.name, attr.value);
        }
        if (button) {
          if (old.textContent !== next.textContent) old.textContent = next.textContent;
        } else patchOrders(old, next);
      } else old.replaceWith(next);
    }
    available.forEach(node => node.remove());
  }

  function orderBoard(root, site, html) {
    if (root._orderSite !== site || !$('.queue-panel', root)) {
      root._orderSite = site;
      root.innerHTML = html;
      return;
    }
    const template = document.createElement('template');
    template.innerHTML = html;
    const active = document.activeElement;
    const here = active?.closest('.order-card, .queue-panel, .bulk-form');
    const point = here && root.contains(here) ? here : $$('.order-card', root).find(node => {
      const box = node.getBoundingClientRect();
      return box.bottom > 0 && box.top < innerHeight;
    });
    const anchor = point && point.getBoundingClientRect();
    const focus = describeFocus(root);
    // Transfer only drafts from this same site and unit, not a row index.
    const drafts = new Map();
    const draftKey = input => input.id || input.closest('[data-bulk-key]')?.dataset.bulkKey;
    for (const input of $$('input', root)) {
      const key = draftKey(input);
      if (key && input.value !== input.defaultValue) drafts.set(key, input.value);
    }
    for (const input of $$('input', template.content)) {
      const key = draftKey(input);
      if (drafts.has(key)) input.value = drafts.get(key);
    }
    for (const field of $$('select[id]', root)) {
      const replacement = template.content.getElementById(field.id);
      if (replacement && [...replacement.options].some(option => option.value === field.value)) replacement.value = field.value;
    }
    const rows = new Map($$('[data-bulk-key]', template.content).map(row => [row.dataset.bulkKey, row]));
    for (const old of $$('[data-bulk-key]', root).reverse()) {
      const row = rows.get(old.dataset.bulkKey);
      if (row) row.parentNode.prepend(row);
    }
    patchOrders(root, template.content);
    root._focus = focus;
    root._afterOrders = () => {
      if (focus && !active.isConnected && point?.isConnected && document.activeElement === root) {
        const fallback = $('[data-cancel]', point) || $('h2, h3, input', point);
        if (fallback) {
          if (fallback.matches('h2, h3')) fallback.tabIndex = -1;
          fallback.focus({ preventScroll: true });
        }
      }
      if (!point?.isConnected || !anchor || anchor.top >= innerHeight || anchor.bottom <= 0) return;
      const change = point.getBoundingClientRect().top - anchor.top;
      if (Math.abs(change) >= 1) window.scrollBy({ top: change, behavior: 'instant' });
    };
  }

  function finishOrders(root) {
    finish(root);
    root._afterOrders?.();
    delete root._afterOrders;
  }

  /** Cancel buttons ask first, say what was refunded, and refresh the orders. */
  function wireCancel(root, pathOf, reload) {
    $$('[data-cancel]', root).forEach((button) => button.addEventListener('click', () => withButtonLock(button, async () => {
      const sure = await confirmAction({ title: t('gameplay.cancel_title'), text: button.hasAttribute('data-cancel-demolition') ? t('gameplay.buildings.keep_level') : t('gameplay.cancel_text'), confirm: t('gameplay.cancel_confirm'), danger: true });
      if (!sure) return;
      try {
        notify({ tone: 'good', id: 'order', text: refundText(await send(pathOf(button.dataset.cancel))) });
      } catch (error) {
        notify({ tone: 'danger', id: 'order', text: error.message });
      }
      shell.refresh();
      reload();
    })));
  }

  /** Buttons with `data-order` place an order. `place` returns the text of the success. */
  function wireOrder(root, selector, placeOrder, reload) {
    $$(selector, root).forEach((button) => {
      // The button survives price and queue changes. Replace its handler.
      button.onclick = async function submitOrder() {
        if (!readyToOrder(button)) return;
        if (confirmQueuePayment && button.hasAttribute('data-payment-warning')) {
          const remember = { label: t('forecast.build.always') };
          const confirmed = await confirmAction({
            title: button.getAttribute('aria-label'),
            text: $('[data-shortfall]', button.closest('.order-card')).textContent,
            confirm: t('gameplay.buildings.queue_anyway'), remember
          });
          if (!confirmed) return;
          // A live update can replace the order while the dialog is open.
          if (!button.isConnected || button.onclick !== submitOrder || !button.dataset.payLater || !readyToOrder(button)) {
            return notify({ tone: 'warn', id: 'order', text: t('refusals.changed_meanwhile') });
          }
          if (remember.checked) {
            api('/api/themes/user/preferences', { method: 'PUT', body: jsonBody({ confirmQueuePayment: false }) })
              .then(() => {
                confirmQueuePayment = false;
                answers.drop('/api/themes/current');
                answers.drop('/api/themes/user/preferences');
              })
              .catch(error => notify({ tone: 'danger', id: 'account', text: error.message }));
          }
        }
        return withButtonLock(button, async () => {
          try {
            notify({ tone: 'good', id: 'order', text: await placeOrder(button) });
          } catch (error) {
            return notify({ tone: 'danger', id: 'order', text: error.message });
          }
          shell.refresh();
          reload();
        });
      };
    });
  }

  // --- Unit orders, used by the shipyard, the defences, the silo and moons ---

  /** Queue reservations survive stock ticks. Delivered units already count in held. */
  function unitLimits(option, held, { queue = [], builds = [], silo } = {}) {
    const key = ruleKey(option.shipType);
    const reserved = queue.filter(o => ruleKey(o.shipType ?? o.itemType) === key)
      .reduce((sum, o) => sum + Math.max(0, numeric(o.count ?? o.quantity) - numeric(o.delivered)), 0);
    const limit = option.maxPerPlanet ?? option.maxPerMoon ?? (option.class === 'defence' ? 2147483647 : Infinity);
    const room = Math.max(0, limit - held - reserved);
    const max = Math.min(option.maxPerOrder ?? 100000, room, silo ? Math.floor(silo.free / silo.perUnit) : Infinity);
    let reason = '';
    if (option.available === false) reason = t('gameplay.locked');
    else if (option.onVacation) reason = t('refusals.on_vacation');
    else if (builds.some(o => o.isDemolition)) reason = t('gameplay.buildings.demolition_busy');
    else if (builds.some(o => o.status !== 'waiting' && ruleKey(o.buildingType ?? o.itemType) === 'shipyard')) reason = t('refusals.shipyard_upgrading');
    else if (queue.length && queue.filter(o => o.status === 'waiting').length >= option.maxWaitingOrders)
      reason = t('refusals.shipyard_queue_full', { limit: option.maxWaitingOrders });
    else if (!room) reason = t('refusals.unit_count_full');
    return { max, reason, silo };
  }

  function unitBlock(units, quantity) {
    if (units.reason) return units.reason;
    const { max, silo } = units;
    const valid = Number.isSafeInteger(quantity) && quantity > 0;
    const needed = silo && (valid ? quantity : 1) * silo.perUnit;
    if (silo && needed > silo.free) return t('refusals.silo_full', { ...silo, needed });
    if (!max) return t('tooltips.unit_limit');
    if (!valid) return t('gameplay.whole_number');
    return quantity > max ? t('refusals.quantity_out_of_range', { max }) : '';
  }

  function mostUnits(option, stock, units) {
    if (units.reason) return 0;
    const paid = ['metal', 'crystal', 'deuterium'].filter((name) => numeric(option[name]) > 0).map((name) => Math.floor(numeric(stock[name]) / numeric(option[name])));
    return Math.max(0, Math.min(units.max, ...paid));
  }

  // At a boundary, subtract using the preceding range and add using the
  // next one. Typed counts and odd order limits stop at the nearest step.
  function unitStep(count, direction) {
    const n = Math.max(0, direction < 0 ? count - 1 : count);
    if (n < 5) return 1;
    if (n < 25) return 5;
    if (n < 100) return 25;
    if (n < 300) return 50;
    if (n < 1000) return 100;
    const scale = 10 ** Math.floor(Math.log10(n));
    return n < 2.5 * scale ? scale / 4 : n < 5 * scale ? scale / 2 : scale;
  }

  function unitStepTarget(count, direction, max) {
    const step = unitStep(count, direction);
    const target = direction < 0 ? (Math.ceil(count / step) - 1) * step : (Math.floor(count / step) + 1) * step;
    return Math.max(0, Math.min(target, max));
  }

  // Steps price a future order. Max is the affordable amount right now.
  function unitQuantityButtons(name, most, units, field = '') {
    const label = escapeHtml(t('gameplay.amount_named', { name }));
    const why = most ? '' : unitBlock(units, 1) || t('tooltips.unit_short');
    const down = t('gameplay.remove_units', { name, amount: 1 });
    const up = t('gameplay.add_units', { name, amount: 1 });
    return `<div class="unit-steps" role="group" data-unit-name="${escapeHtml(name)}" aria-label="${label}">
      <button type="button" class="secondary compact-button" data-unit-step="-1" aria-label="${escapeHtml(down)}" disabled>${icon('minus')}</button>
      <input ${field ? `id="${field}" name="quantity" required` : units.reason || !units.max ? 'disabled' : ''} type="number" min="${field ? 1 : 0}" max="${units.max}" inputmode="numeric" placeholder="0" step="1" aria-label="${label}">
      <button type="button" class="secondary compact-button" data-unit-step="1" aria-label="${escapeHtml(up)}"${refusal(unitBlock(units, 1)) || tipText(up)}>${icon('plus')}</button>
      <button type="button" class="secondary compact-button" data-most="${most}" aria-label="${escapeHtml(t('gameplay.most_named', { name, amount: most }))}"${refusal(why) || tipText(t('gameplay.most', { amount: most }))}>${icon('quantity-max')}</button>
    </div>`;
  }

  function showUnitMax(button, name, most, reason) {
    if (button.dataset.most === String(most) && (!reason || button.dataset.tip === reason)) return;
    button.dataset.most = most;
    button.setAttribute('aria-label', t('gameplay.most_named', { name, amount: most }));
    refuse(button, reason);
    if (!reason) button.dataset.tip = t('gameplay.most', { amount: most });
  }

  // Number controls also accept signs, decimals and exponents. Reject the
  // entire edit so pasting "1.5" never silently becomes an order for 15.
  const unitCountField = target => target?.matches?.('.unit-steps input, input[data-ship], input[data-jump], input[data-unit], #launch-missiles');
  if (typeof document !== 'undefined') {
    const previous = new WeakMap();
    document.addEventListener?.('focusin', ({ target }) => {
      if (unitCountField(target)) previous.set(target, target.value);
    }, true);
    for (const kind of ['beforeinput', 'paste', 'drop']) {
      document.addEventListener?.(kind, event => {
        if (!unitCountField(event.target)) return;
        const text = event.data ?? (event.clipboardData || event.dataTransfer)?.getData('text/plain');
        if (text && /[^0-9]/.test(text)) event.preventDefault();
      }, true);
    }
    document.addEventListener?.('input', ({ target }) => {
      if (!unitCountField(target)) return;
      if (target.validity.badInput || /[^0-9]/.test(target.value)) target.value = previous.get(target) || '';
      else previous.set(target, target.value);
    }, true);
  }

  function repeatUnitStep(button, change) {
    let repeated = false;
    button.addEventListener('pointerdown', event => {
      if (!event.isPrimary || event.button !== 0 || button.disabled || button.getAttribute('aria-disabled') === 'true') return;
      repeated = false;
      const controller = new AbortController();
      const options = { signal: controller.signal, capture: true };
      const stop = () => { clearTimeout(timer); controller.abort(); };
      const release = next => { if (next.pointerId === event.pointerId) stop(); };
      let delay = 165;
      const tick = () => {
        if (!button.isConnected || document.hidden || button.disabled || button.getAttribute('aria-disabled') === 'true') return stop();
        repeated = true;
        change();
        delay = Math.max(75, delay - 12);
        timer = setTimeout(tick, delay);
      };
      let timer = setTimeout(tick, 370);
      for (const type of ['pointerup', 'pointercancel', 'lostpointercapture']) window.addEventListener(type, release, options);
      // A price update can resize the row under a stationary pointer.
      // Keep tracking the actual press until release or a deliberate drag away.
      if (button.hasPointerCapture?.(event.pointerId) === false && event.isTrusted) button.setPointerCapture(event.pointerId);
      button.addEventListener('pointermove', next => {
        if (next.pointerId !== event.pointerId) return;
        const rect = button.getBoundingClientRect();
        if (next.clientX < rect.left - 10 || next.clientX > rect.right + 10 ||
            next.clientY < rect.top - 10 || next.clientY > rect.bottom + 10) stop();
      }, options);
      window.addEventListener('blur', stop, { signal: controller.signal });
      document.addEventListener('visibilitychange', stop, options);
    });
    button.addEventListener('click', event => {
      if (!repeated || !event.detail) change();
      repeated = false;
    });
  }

  function wireUnitQuantity(container, input, units) {
    const steps = $$('[data-unit-step]', container);
    const name = $('.unit-steps', container).dataset.unitName;
    const quantity = () => Number.isSafeInteger(input.valueAsNumber) && input.valueAsNumber > 0 ? input.valueAsNumber : 0;
    const update = () => {
      const count = quantity();
      for (const button of steps) {
        const direction = Number(button.dataset.unitStep);
        const down = direction < 0;
        button.disabled = down && !count;
        const target = unitStepTarget(count, direction, units.max);
        const amount = Math.abs(target - count) || unitStep(count, direction);
        const label = t(down ? 'gameplay.remove_units' : 'gameplay.add_units', { name, amount });
        button.setAttribute('aria-label', label);
        const reason = down ? units.reason : unitBlock(units, count + amount);
        refuse(button, reason);
        if (!reason) button.dataset.tip = label;
      }
    };
    input.addEventListener('input', update);
    update();
    for (const button of [...steps, $('[data-most]', container)]) {
      const change = () => {
        if (button.disabled || button.getAttribute('aria-disabled') === 'true') return;
        const direction = Number(button.dataset.unitStep);
        const amount = direction ? unitStepTarget(quantity(), direction, units.max) : Number(button.dataset.most);
        if (amount === 0 && direction < 0) input.focus({ preventScroll: true });
        else if (unitBlock(units, amount)) return;
        input.value = amount ? String(amount) : '';
        input.dispatchEvent(new Event('input', { bubbles: true }));
      };
      if (button.hasAttribute('data-unit-step')) repeatUnitStep(button, change);
      else button.addEventListener('click', change);
    }
  }

  // Waiting batch estimates already include earlier batches. Capture the
  // absolute tail once, so editing the quantity never restarts the wait.
  function unitQueueUntil(queue = []) {
    if (queue.some(row => row.status === 'paused')) return null;
    let remaining = 0;
    for (const row of queue) {
      const end = row.completesInSeconds ?? row.finishesInSeconds;
      if (Number.isFinite(end)) remaining = Math.max(remaining, end);
    }
    return remaining ? serverNow() + remaining * 1000 : 0;
  }

  function unitTotals(cost, seconds, stock = null, until = 0) {
    const finish = showOrderEndTime() && until !== null && seconds > 0;
    const totalTime = until > 0 && orderDurationMode === 'total';
    const duration = formatDuration(seconds);
    const tip = finish ? t('gameplay.total_duration') + ' · ' + duration : '';
    return `<div class="unit-totals">
      <span class="order-caption">${escapeHtml(t('gameplay.total_cost'))}</span>${costList(cost, stock)}
      <span class="order-caption">${escapeHtml(t(finish ? 'gameplay.finish_time' : totalTime ? 'gameplay.with_queue' : 'gameplay.total_duration'))}</span>
      ${finish ? `<span class="order-time" aria-live="off" tabindex="0" aria-description="${escapeHtml(tip)}"${tipText(tip)}>${icon('clock')}${orderFinishMarkup(seconds, until)}</span>`
        : `<span class="order-time">${icon('clock')}${totalTime ? totalTimeMarkup(seconds, until) : escapeHtml(duration)}</span>`}
      ${until > 0 ? queueBreakdown(seconds, until) : ''}
    </div>`;
  }

  function unitCard(option, stock, held, context) {
    const key = ruleKey(option.shipType);
    const units = unitLimits(option, held, context);
    const most = mostUnits(option, stock, units);
    const field = `count-${key}`;
    const name = unitName(key);
    const until = unitQueueUntil(context?.queue);
    return orderCard({
      symbol: `u-${key}`, title: name, about: aboutUnit(key), key,
      badge: ownedChip(held), until,
      cost: { metal: option.metal, crystal: option.crystal, deuterium: option.deuterium }, stock, units, seconds: option.buildTimeSeconds,
      action: `<form method="post" class="unit-form" data-unit="${escapeHtml(option.shipType)}" data-yard-until="${until}" novalidate>${unitQuantityButtons(name, most, units, field)}<div data-unit-total role="status" aria-atomic="true" hidden></div><button type="submit"${refusal(unitBlock(units, 0) || t('gameplay.whole_number'))} aria-label="${escapeHtml(t('gameplay.order_named', { name }))}">${escapeHtml(t('gameplay.order'))}</button><p class="form-feedback" role="status"></p></form>`
    });
  }

  /** `option` has the price of a unit. */
  const lockedCard = (symbol, node, title, about, option, stock) => orderCard({
    symbol, title, about, key: ruleKey(node.id), locked: true, stock,
    cost: option ? { metal: option.metal, crystal: option.crystal, deuterium: option.deuterium } : null,
    badge: `<span class="status-chip locked">${escapeHtml(t('gameplay.locked'))}</span>`,
    body: requirementList(node.requirements, { onlyMissing: true, storage: storageNeed(option, stock) })
  });

  /** `order(unit, quantity)` sends it. Shows the total before that, live. */
  function wireUnitForms(root, options, order, reload) {
    $$('.unit-form', root).forEach((form) => {
      const input = $('input', form);
      const option = options.find((item) => item.shipType === form.dataset.unit);
      const summary = $('[data-unit-total]', form);
      const total = () => {
        feedback(form, '');
        const count = Number(input.value);
        summary.hidden = !Number.isSafeInteger(count) || count < 1 || count > Number(input.max);
        summary.innerHTML = summary.hidden ? '' : unitTotals({
          metal: numeric(option.metal) * count,
          crystal: numeric(option.crystal) * count,
          deuterium: numeric(option.deuterium) * count
        }, option.buildTimeSeconds * count, null, form.dataset.yardUntil === 'null' ? null : numeric(form.dataset.yardUntil));
        const line = $('[data-wait]', form.closest('.order-card'));
        drawWait(line);
      };
      input.addEventListener('input', total);
      wireUnitQuantity(form, input, JSON.parse($('[data-wait]', form.closest('.order-card')).dataset.wait).units);
      if (input.value) total();
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        const quantity = Number(input.value);
        if (!Number.isSafeInteger(quantity) || quantity < 1) {
          total();
          feedback(form, t('gameplay.whole_number'), true);
          return input.focus();
        }
        const submit = $('[type="submit"]', form);
        if (!readyToOrder(submit, quantity)) return;
        withButtonLock(submit, async () => {
          try {
            await order(option.shipType, quantity);
            feedback(form, '');
            input.value = '';
            input.dispatchEvent(new Event('input'));
            notify({ tone: 'good', id: 'order', text: t('gameplay.ordered', { amount: quantity, name: unitName(option.shipType) }) });
          } catch (error) {
            return feedback(form, error.message, true);
          }
          shell.refresh();
          reload();
        }).finally(() => {
          if (form.isConnected) drawWait($('[data-wait]', form.closest('.order-card')));
        });
      });
    });
  }

  /** The queue of units of a planet or moon. */
  function shipyardTiming(orders) {
    const active = orders.find(isRunning);
    if (!active) return '';
    const seconds = row => row.completesInSeconds ?? row.finishesInSeconds;
    const finish = seconds(active);
    const next = active.nextUnitInSeconds;
    const left = numeric(active.count ?? active.quantity) - numeric(active.delivered);
    const now = serverNow();
    const timer = (key, duration, extra = '') => `<span>${escapeHtml(t(key))} <time class="queue-time" data-ends="${now + duration * 1000}"${extra}>${escapeHtml(formatDuration(duration))}</time></span>`;
    const times = [];
    if (left > 1 && Number.isFinite(next) && next <= finish) {
      // Continue ticking through a large batch without fetching the page per unit.
      const period = Math.max(1, (finish - next) * 1000 / (left - 1));
      times.push(timer('gameplay.next_unit', next, ` data-unit-period="${period}" data-batch-end="${now + finish * 1000}"`));
    }
    if (orders.length > 1) {
      let end = finish;
      for (const order of orders) end = Math.max(end, seconds(order));
      if (Number.isFinite(end)) times.push(timer('gameplay.all_orders', end));
    }
    return times.length ? `<div class="yard-timing">${times.join('')}</div>` : '';
  }

  const unitQueueItem = (order) => {
    const seconds = order.completesInSeconds ?? order.finishesInSeconds;
    const name = unitName(order.shipType ?? order.itemType);
    const count = numeric(order.count ?? order.quantity);
    return {
      order, title: t('gameplay.count_of', { amount: count, name }),
      detail: t('gameplay.delivered', { delivered: numeric(order.delivered), amount: count }),
      remaining: isRunning(order) ? seconds : null, total: seconds,
      action: cancelButton(order.orderId, name)
    };
  };
