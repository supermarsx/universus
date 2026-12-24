
  // --- Too little energy (ECO-013 to ECO-017) ---------------------------------
  // The server works out what is lost and what an order changes; here it is
  // only said, always with a sign and in words, never by colour alone.

  const MINE_OF = { metal_mine: 'metal', crystal_mine: 'crystal', deuterium_synthesizer: 'deuterium' };
  const ENERGY_PAGE = '/buildings#energy';
  /** A mine at 99.6 % does not work at full output. */
  const wholePercent = (factor) => Math.min(99, Math.round(numeric(factor) * 100));

  /** `{ percent, lost }` of a planet whose mines work slower for want of energy, otherwise null. */
  function shortageOf({ energy, productionFactor, lostToEnergy, onVacation }) {
    if (onVacation || numeric(energy?.net) >= 0 || numeric(productionFactor ?? 1) >= 1) return null;
    const lost = Object.fromEntries(STOCKS.map((name) => [name, numeric(lostToEnergy?.[name])]).filter(([, amount]) => amount > 0));
    return { percent: wholePercent(productionFactor), lost };
  }

  /** The answer about energy in the words of the answer about resources. */
  const shortageIn = (outlook) => shortageOf({
    energy: { net: outlook.net }, productionFactor: outlook.productionFactor,
    lostToEnergy: Object.fromEntries(outlook.mines.map((mine) => [MINE_OF[mine.building], Math.round(numeric(mine.fullPerHour) - numeric(mine.perHour))]))
  });

  /** The strip on top of a page. `ways` is HTML. */
  function energyStrip(short, ways) {
    if (!short) return '';
    const lost = Object.keys(short.lost).length ? `${escapeHtml(t('forecast.short.lost', { amounts: amountsText(short.lost) }))} ` : '';
    return `<section class="callout energy-strip" id="energy" tabindex="-1" aria-labelledby="energy-title"><span class="energy-sign">${icon('warning')}</span><div><h2 id="energy-title">${escapeHtml(t('forecast.short.title', { percent: short.percent }))}</h2><p>${lost}<a href="/help/resources#shortage">${escapeHtml(t('forecast.short.help'))}</a></p>${ways}</div></section>`;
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

  /** On the card of a building: what the mine makes, and what the next level does to energy. */
  function energyLines(key, outlook) {
    if (!outlook) return '';
    const mine = outlook.mines.find((item) => item.building === key);
    const next = outlook.nextLevels.find((item) => item.building === key);
    const lines = [];
    if (mine) {
      const full = Math.round(numeric(mine.fullPerHour));
      const now = Math.round(numeric(mine.perHour));
      lines.push(now < full
        ? `<p class="mine-line is-short">${icon('warning')}<span>${escapeHtml(t('forecast.mine.short', { now, full, lost: signed(now - full), energy: numeric(mine.energy) }))}</span></p>`
        : `<p class="mine-line">${icon('energy')}<span>${escapeHtml(t('forecast.mine.now', { full, energy: numeric(mine.energy) }))}</span></p>`);
    }
    if (next && next.gain !== null && numeric(next.net) < 0) {
      const words = t('forecast.next.short', { net: signed(next.net), percent: wholePercent(next.productionFactor), name: RESOURCE_LABELS[MINE_OF[key]](), gain: signed(Math.round(numeric(next.gain))), full: signed(Math.round(numeric(next.fullGain))) });
      lines.push(`<p class="order-reason${next.outputFalls ? ' is-falling' : ''}">${icon('warning')}<span>${escapeHtml(words)}${next.outputFalls ? ` <strong>${escapeHtml(t('forecast.next.falls'))}</strong>` : ''}</span></p>`);
    }
    return lines.join('');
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
