
  // --- Too little energy (ECO-013 to ECO-017) ---------------------------------
  // The server works out what is lost and what an order changes; here it is
  // only said, always with a sign and in words, never by colour alone.

  const MINE_OF = { metal_mine: 'metal', crystal_mine: 'crystal', deuterium_synthesizer: 'deuterium' };
  const ENERGY_PAGE = '/buildings#energy';
  const wholePercent = (factor) => Math.round(numeric(factor) * 100);
  /** Less than one percent, or less than one unit an hour, is nobody's worry: no warning for it. */
  const isSlight = (factor, lost) => 1 - numeric(factor) < .01 || lost < 1;

  /** `{ energy, percent, lost }` of a planet whose mines work noticeably slower for want of energy, otherwise null. */
  function shortageOf({ energy, productionFactor, lostToEnergy, onVacation }) {
    if (onVacation || numeric(energy?.net) >= 0) return null;
    const lost = Object.fromEntries(STOCKS.map((name) => [name, numeric(lostToEnergy?.[name])]).filter(([, amount]) => amount > 0));
    // A gateway that does not tell what is lost still tells the share.
    if (isSlight(productionFactor ?? 1, lostToEnergy ? sum(lost) : 1)) return null;
    return { energy: -numeric(energy.net), percent: wholePercent(productionFactor), lost };
  }
  /** Below zero, but without an effect that anyone would notice. */
  const hardlyShort = (projection) => !projection.onVacation && numeric(projection.energy?.net) < 0 && !shortageOf(projection);

  /** The answer about energy in the words of the answer about resources. */
  const shortageIn = (outlook) => shortageOf({
    energy: { net: outlook.net }, productionFactor: outlook.productionFactor,
    lostToEnergy: Object.fromEntries(outlook.mines.map((mine) => [MINE_OF[mine.building], Math.round(numeric(mine.fullPerHour) - numeric(mine.perHour))]))
  });

  /** The strip on top of a page. `ways` is HTML. */
  function energyStrip(short, ways) {
    if (!short) return '';
    const lost = Object.keys(short.lost).length ? `${escapeHtml(t('forecast.short.lost', { amounts: amountsText(short.lost) }))} ` : '';
    return `<section class="callout energy-strip" id="energy" tabindex="-1" aria-labelledby="energy-title"><span class="energy-sign">${icon('warning')}</span><div><h2 id="energy-title">${escapeHtml(t('forecast.short.title', { amount: short.energy }))}</h2><p>${escapeHtml(t('forecast.short.percent', { percent: short.percent }))} ${lost}<a href="/help/resources#shortage">${escapeHtml(t('forecast.short.help'))}</a></p>${ways}</div></section>`;
  }

  const waysLink = () => `<p><a class="button secondary compact-button" href="${ENERGY_PAGE}">${escapeHtml(t('forecast.short.show_ways'))}</a></p>`;

  /** Each order that ends the shortage, with its price and time. */
  function energyWays(ways, stock) {
    if (!ways.length) return `<p>${escapeHtml(t('forecast.short.no_way'))}</p>`;
    const way = (item) => {
      const key = ruleKey(item.item);
      const isUnit = item.count !== null;
      const label = isUnit ? t('gameplay.count_of', { amount: numeric(item.count), name: unitName(key) }) : t('gameplay.to_level', { name: buildingName(key), level: numeric(item.level) });
      const price = item.ordered ? `<span>${escapeHtml(t('forecast.short.ordered'))}</span>`
        : `${costList({ metal: item.metal, crystal: item.crystal, deuterium: item.deuterium }, stock)}<span class="order-time">${icon('clock')}<span class="sr-only">${escapeHtml(t('gameplay.duration'))}</span>${escapeHtml(formatDuration(item.seconds))}</span>`;
      return `<li><a href="${isUnit ? '/shipyard' : '/buildings'}?for=${id(key)}">${icon(`${isUnit ? 'u' : 'b'}-${key}`)}<span>${escapeHtml(label)}</span></a>${price}</li>`;
    };
    return `<h3>${escapeHtml(t('forecast.short.ways'))}</h3><ul class="energy-ways">${ways.map(way).join('')}</ul>`;
  }

  /**
   * What the next level of a mine does to energy: `{ tone, lines }`, one thought
   * a line. `tone` is '' while hardly anything changes, otherwise 'short', or
   * 'falling' if all mines together make less than now.
   */
  function nextEnergy(key, next, outlook) {
    if (!next || next.gain === null || numeric(next.net) >= 0) return { tone: '', lines: [] };
    const amount = -numeric(next.net);
    const [gain, full, factor] = [next.gain, next.fullGain, next.productionFactor].map(numeric);
    const all = (name) => outlook.mines.reduce((total, mine) => total + numeric(mine[name]), 0);
    const fall = next.outputFalls ? all('perHour') - (all('fullPerHour') + full) * factor : 0;
    const isFalling = fall >= 1;
    if (!isFalling && isSlight(factor, full - gain)) return { tone: '', lines: [t('forecast.next.slight', { amount })] };
    const name = RESOURCE_LABELS[MINE_OF[key]]();
    const [more, most] = [gain, full].map((value) => signed(Math.round(value)));
    const solar = outlook.nextLevels.find((item) => item.building === 'solar_plant');
    // The server rounds each of the three down, so one more is asked for.
    const covers = solar && numeric(solar.net) - numeric(outlook.net) > amount;
    return {
      tone: isFalling ? 'falling' : 'short',
      lines: [
        isFalling && t('forecast.next.falls', { amount: Math.round(fall) }),
        t('forecast.next.short', { amount }),
        1 - factor >= .01 && t('forecast.next.percent', { percent: wholePercent(factor) }),
        // Two figures that look the same say nothing.
        full - gain >= 1 ? t('forecast.next.gain_full', { name, gain: more, full: most }) : t('forecast.next.gain', { name, gain: more }),
        covers ? t('forecast.next.covers', { name: buildingName('solar_plant'), level: numeric(solar.level) }) : t('forecast.next.helps')
      ].filter(Boolean)
    };
  }

  /**
   * The last item in the price of a mine, in the form of the others: the energy
   * the next level needs, or with a warning what is missing after it. Everything
   * else is in its tooltip. Empty for other buildings.
   */
  function energyLines(key, outlook) {
    if (!outlook) return '';
    const mine = outlook.mines.find((item) => item.building === key);
    const next = outlook.nextLevels.find((item) => item.building === key);
    const short = mine && shortageIn(outlook);
    let { tone, lines } = nextEnergy(key, next, outlook);
    let net = next?.net;
    if (!tone && short) {
      // No further level to order, but this one is short already.
      tone = 'short';
      net = outlook.net;
      lines = [t('forecast.short.title', { amount: short.energy }), t('forecast.short.percent', { percent: short.percent })];
    }
    const needs = next && next.gain !== null ? numeric(outlook.net) - numeric(next.net) : 0;
    if (!tone && needs <= 0) return '';
    const rows = [];
    if (mine) {
      rows.push([t('forecast.mine.now', { name: RESOURCE_LABELS[MINE_OF[key]]() }), formatNumber(Math.round(numeric(mine.perHour))), short ? 'warn' : '']);
      if (short && numeric(mine.fullPerHour) - numeric(mine.perHour) >= 1) rows.push([t('forecast.mine.full'), formatNumber(Math.round(numeric(mine.fullPerHour)))]);
      rows.push([t('forecast.mine.energy'), formatNumber(mine.energy)]);
    }
    const title = { '': RESOURCE_LABELS.energy(), short: t('forecast.energy_low'), falling: t('forecast.next.title') }[tone];
    const label = tone ? lines[0] : t('forecast.mine.needs', { energy: needs });
    return `<li class="resource-energy energy-mark${tone ? ' is-short' : ''}${tone === 'falling' ? ' is-falling' : ''}"><button type="button" class="tip-word" aria-label="${escapeHtml(label)}"${tipCard({ icon: tone ? 'warning' : 'energy', title, text: lines, rows })}>${icon('energy')}<span>${escapeHtml(tone ? signed(net) : formatNumber(needs))}</span>${tone ? icon('warning') : ''}</button></li>`;
  }

  /** Beside the name of a planet in a list. Nothing while its figures are not known. */
  const energyMark = (planet) => (outlooks.get(String(planet.id))?.short ? `<span class="colony-short">${icon('warning')}${escapeHtml(t('forecast.short.colony'))}</span>` : '');

  /** `#energy` leads to the strip, once it is there. */
  function showEnergy(root) {
    const strip = window.location.hash === '#energy' && $('#energy', root);
    if (!strip || root.dataset.shownEnergy) return;
    root.dataset.shownEnergy = 'yes';
    strip.focus({ preventScroll: true });
    strip.scrollIntoView({ block: 'center' });
  }
