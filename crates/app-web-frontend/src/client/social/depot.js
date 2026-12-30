  // --- Alliance depot --------------------------------------------------------------

  // The API rounds fuel per hour up. Scaling it gives an upper bound,
  // including when the remaining time is less than an hour.
  function supplyChoices(fleet) {
    const limit = Math.floor(numeric(fleet.longestExtensionSeconds) / 60);
    if (limit < 1) return [];
    const minutes = [1, 5, 15, 30].filter((value) => value < limit);
    for (let value = 60; value < limit; value += 60) minutes.push(value);
    return [...minutes, limit].map((value) => [value * 60, t('social.depot.option', {
      duration: formatDuration(value * 60), amount: Math.ceil(numeric(fleet.deuteriumPerHour) * value / 60)
    })]);
  }

  async function loadDepot(root) {
    const reload = () => loadDepot(root);
    loading(root, t('gameplay.loading'));
    try {
      const { planet } = await chosenPlanet(root);
      const [depot, rules] = await Promise.all([api(`/api/depot/${id(planet.id)}`), jointRules()]);
      const supply = rules.acsDefendEnabled && rules.depotDeuteriumPerHour > 0;
      const about = rules.unavailable ? t('gameplay.joint.unavailable') : supply ? t('social.depot.about') : t('refusals.depot_supply_disabled');
      const keys = root._depotKeys ||= orderKeys();
      const guest = (fleet) => {
        const options = supply ? supplyChoices(fleet) : [];
        return `<li class="trade" data-guest="${escapeHtml(fleet.fleetId)}"><div><strong>${playerName(fleet.username)}</strong><small>${escapeHtml(t(fleet.atMoon ? 'social.depot.at_moon' : 'social.depot.at_planet'))} · ${escapeHtml(t('social.depot.per_hour', { amount: numeric(fleet.deuteriumPerHour) }))}</small></div><div class="trade-end"><small>${escapeHtml(t('social.depot.holds'))}</small>${countdown(fleet.holdsUntil)}</div>${options.length ? `<form method="post" class="depot-form" data-fleet="${escapeHtml(fleet.fleetId)}" novalidate>${choiceHtml({ fieldId: `seconds-${fleet.fleetId}`, name: 'seconds', label: t('social.depot.longer'), empty: t('social.choose'), options })}<button type="submit">${escapeHtml(t('social.depot.supply'))}</button><p class="form-feedback" role="status"></p></form>` : `<p class="idle">${escapeHtml(t('social.depot.longest'))}</p>`}</li>`;
      };
      const portrait = art.html('alliance_depot', { size: 160, level: numeric(depot.level), place: planet, lazy: false });
      const building = '/buildings?for=alliance_depot';
      root.innerHTML = `<section class="panel depot-head"><a class="depot-portrait" href="${building}" aria-label="${escapeHtml(t('gameplay.building.alliance_depot'))}">${portrait || icon('b-alliance_depot')}</a><div><h2 dir="auto">${escapeHtml(planet.name)} ${place(planet)}</h2><p>${escapeHtml(about)}</p></div>${levelChip(depot.level)}</section>
        ${!supply && !depot.fleets.length ? '' : numeric(depot.level) || depot.fleets.length ? `<section class="panel">${panelHead(t('social.depot.guests'), depot.fleets.length)}<p>${escapeHtml(t('social.depot.capacity', { amount: numeric(depot.available) }))}</p>${depot.fleets.length ? `<ul class="trade-list">${depot.fleets.map(guest).join('')}</ul>` : emptyState(t('social.depot.no_guests'))}</section>` : `<section class="panel empty-page"><h2>${escapeHtml(t('social.depot.none'))}</h2><p>${escapeHtml(t('social.depot.none_text'))}</p><a class="button secondary" href="${building}">${escapeHtml(t('social.depot.build'))}</a></section>`}`;
      $$('.depot-form', root).forEach((form) => whenSent(form, async (fields) => {
        if (!fields.seconds.value) throw new Error(t('social.choose'));
        const answer = await send(`/api/depot/${id(planet.id)}/supply`, keys.sign({ fleetId: form.dataset.fleet, holdSeconds: numeric(fields.seconds.value) }));
        keys.done();
        notify({ tone: 'good', id: 'depot', text: t('social.depot.supplied', { amount: numeric(answer.deuterium), time: shortMoment(answer.holdsUntil) }) });
        page.edited = false;
        shell.refresh();
        reload();
      }));
      startCountdowns(root, soon(reloadView));
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

