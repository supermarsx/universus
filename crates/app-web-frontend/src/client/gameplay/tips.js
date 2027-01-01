
  // --- Tooltips of the game --------------------------------------------------
  // Every figure here comes from the server or runs on from one of its answers
  // like those in the bar. What it does not tell is left out.

  const percentText = (percent) => t('gameplay.percent', { percent: Math.round(percent) });
  /** "in 3h 20m (today 14:05)": how long it takes and when that is. */
  const inTime = (seconds) => t('tooltips.in_time', timesOf(seconds));

  /** `stock` is `storageState` of one resource with its rounded `rate`; energy and Dark Matter have none. */
  function resourceCard(name, { projection, darkMatter, isStale, stock }) {
    const card = { icon: name, portrait: name === 'darkMatter' ? 'dark_matter' : name, title: RESOURCE_LABELS[name](), rows: [], note: isStale ? t('tooltips.stale') : '' };
    if (name === 'darkMatter') {
      card.text = t('tooltips.dark_matter.about');
      if (darkMatter !== null) card.rows.push([t('tooltips.stock'), formatNumber(darkMatter)]);
      return card;
    }
    const factor = numeric(projection.productionFactor);
    const isSlightly = hardlyShort(projection);
    if (name === 'energy') {
      const { supply, demand, net, sources } = projection.energy;
      if (sources) card.rows.push(
        [buildingName('solar_plant'), formatNumber(sources.solarPlant)],
        [buildingName('fusion_reactor'), formatNumber(sources.fusionReactor)],
        [t('gameplay.unit.solar_satellite'), formatNumber(sources.solarSatellite)]
      );
      card.text = isSlightly ? t('forecast.short.slight', { amount: -net }) : t(net < 0 ? 'tooltips.energy.short' : 'tooltips.energy.enough');
      card.rows.push(
        [t('tooltips.energy.supply'), formatNumber(supply), sources ? 'total' : ''], [t('tooltips.energy.demand'), formatNumber(demand)],
        [t('tooltips.energy.net'), signed(net), isSlightly ? 'total' : net < 0 ? 'total danger' : 'total good'],
        [t('tooltips.energy.mines'), percentText(factor * 100), factor < 1 && !isSlightly ? 'warn' : '']
      );
      return card;
    }
    const { rate, cap, percent, isFull, isNear } = stock;
    const amount = Math.floor(stock.amount);
    const parts = projection.productionBreakdown;
    const base = numeric({ metal: parts.baseMetalPerHour, crystal: parts.baseCrystalPerHour }[name]);
    const fuel = name === 'deuterium' ? numeric(parts.fusionFuelPerHour) : 0;
    const mine = buildingName({ metal: 'metal_mine', crystal: 'crystal_mine', deuterium: 'deuterium_synthesizer' }[name]);
    card.rows.push([t('tooltips.stock'), formatNumber(amount)], [t('gameplay.production.storage'), formatNumber(cap)]);
    if (cap) card.rows.push([t('tooltips.filled'), percentText(percent), isFull || isNear ? 'warn' : '']);
    if (projection.onVacation) card.text = t('gameplay.production.vacation');
    else {
      // The parts add up to the whole, although each was rounded.
      card.rows.push([mine, signed(rate - base + fuel)]);
      if (base) card.rows.push([t('tooltips.base_income'), signed(base)]);
      if (fuel) card.rows.push([buildingName('fusion_reactor'), signed(-fuel), 'warn']);
      card.rows.push([t('gameplay.production.per_hour'), signed(rate), 'total']);
      const missed = shortageOf(projection)?.lost[name];
      if (missed) card.rows.push([t('tooltips.lost_to_energy'), signed(-missed), 'danger']);
      if (stock.lost) {
        card.text = t('tooltips.storage_full');
        card.rows.push([t('tooltips.lost'), signed(-stock.lost), 'warn']);
      } else if (stock.full < Infinity) card.rows.push([t('shell.resource.full'), inTime(stock.full), isNear ? 'warn' : '']);
      else if (stock.empty < Infinity) card.rows.push([t('tooltips.empty'), inTime(stock.empty), 'warn']);
      if (factor < 1 && !isSlightly && !card.text) card.text = t('gameplay.production.short', { percent: Math.round(factor * 100) });
    }
    // One raid takes at most this share of the stock; what a booster keeps comes on top.
    if (Number.isFinite(projection.raidPercent) && !projection.onVacation) {
      card.rows.push([t('tooltips.safe'), formatNumber(amount - Math.floor(amount * projection.raidPercent / 100))]);
    }
    return card;
  }

  /** About one order: `{ title, symbol, cost, seconds, planet }`, as text in the key. */
  registerTip('order', (key) => {
    const { title, symbol, cost, seconds, planet, scenarios, until = 0 } = JSON.parse(key);
    if (scenarios) {
      const now = serverNow();
      const rows = [];
      for (const estimate of scenarios) {
        const delay = Math.max(0, Math.ceil((estimate.until - now) / 1000));
        const price = Object.fromEntries(Object.entries(estimate.cost).filter(([, amount]) => numeric(amount) > 0));
        rows.push([estimate.label, t('gameplay.level', { level: estimate.level }), 'total']);
        rows.push([t('gameplay.levels.cost'), amountsText(price)]);
        if (estimate.until) rows.push([t('gameplay.queue_delay'), formatDuration(delay)]);
        rows.push([t('gameplay.build_time'), formatDuration(estimate.seconds)]);
        if (delay) rows.push([t('gameplay.with_queue'), formatDuration(delay + estimate.seconds), 'total']);
        rows.push([t('tooltips.done_at'), shortMoment(now / 1000 + delay + estimate.seconds)]);
        for (const [resource, , before, after, deficit, detail] of estimate.figures) {
          const label = resource === 'energy' ? RESOURCE_LABELS.energy() : t('forecast.build.hour', { name: RESOURCE_LABELS[resource]() });
          rows.push([label, `${before} → ${after}` + (detail ? ' · ' + detail : ''), deficit ? 'danger' : '']);
        }
      }
      return { title, icon: symbol, rows, note: t('forecast.build.assumption') };
    }
    // Nothing is said about a colony whose figures no answer had.
    const outlook = outlooks.get(String(planet));
    const paid = outlook && waitFor(cost, outlook);
    const rows = STOCKS.filter((name) => numeric(cost[name]) > 0).map((name) => {
      const missing = paid?.missing[name] ?? 0;
      return [RESOURCE_LABELS[name](), missing > 0 ? `${formatNumber(cost[name])} (${t('shell.cost.missing', { amount: missing })})` : formatNumber(cost[name]), missing > 0 ? 'danger' : ''];
    });
    if (numeric(cost.energy) > 0) rows.push([RESOURCE_LABELS.energy(), formatNumber(cost.energy)]);
    if (paid?.seconds) rows.push([t('tooltips.enough'), inTime(paid.seconds), 'total']);
    if (seconds) {
      const delay = until ? Math.max(0, Math.ceil((until - serverNow()) / 1000)) : 0;
      if (delay) rows.push([t('gameplay.queue_delay'), formatDuration(delay)]);
      rows.push([t(symbol.startsWith('u-') ? 'gameplay.per_unit_time' : 'gameplay.duration'), formatDuration(seconds), paid?.seconds || delay ? '' : 'total']);
      if (delay) rows.push([t('gameplay.with_queue'), formatDuration(delay + seconds), 'total']);
      if (until !== null) rows.push([t('tooltips.done_at'), orderFinishText(seconds, until)]);
    }
    return { icon: symbol, title, rows, note: paid?.why ? noWaitText(paid) : paid?.seconds ? t('forecast.current_rate') : '' };
  });
  /** The marks of `forecast.js`, which know what they say now. */
  registerTip('wait', (_, mark) => {
    const line = mark.closest('[data-wait]');
    // Both at once, so that they never differ by a second.
    drawWait(line);
    const shown = waits.get(line);
    return shown ? waitCard(shown) : null;
  });
  registerTip('storage', (_, mark) => storageCard(mark.closest('[data-storage]')));

  const orderTip = (order) => tipLive('order', JSON.stringify(order));

  /** A place by its three numbers. */
  const coordinatesCard = (at) => ({
    icon: 'galaxy', title: place(at),
    rows: [[t('gameplay.galaxy.galaxy'), formatNumber(at.galaxy)], [t('gameplay.galaxy.system'), formatNumber(at.system)], [t('gameplay.galaxy.position'), formatNumber(at.position)]]
  });
  registerTip('place', (key) => coordinatesCard(parsePlace(key)));

  /** A state that others see: what it means for them. */
  const vacationChip = (text) => tipWord(statusChip(text, 'warn'), tipText(t('tooltips.vacation')));
