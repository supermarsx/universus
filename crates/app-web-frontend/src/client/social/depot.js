  // --- Alliance depot --------------------------------------------------------------

  async function loadDepot(root) {
    const reload = () => loadDepot(root);
    loading(root, t('gameplay.loading'));
    try {
      const { planet } = await chosenPlanet(root);
      const depot = await api(`/api/depot/${id(planet.id)}`);
      const keys = root._depotKeys ||= orderKeys();
      const guest = (fleet) => {
        const hours = Math.floor(numeric(fleet.longestExtensionSeconds) / 3600);
        return `<li class="trade" data-guest="${escapeHtml(fleet.fleetId)}"><div><strong>${playerName(fleet.username)}</strong><small>${escapeHtml(t(fleet.atMoon ? 'social.depot.at_moon' : 'social.depot.at_planet'))} · ${escapeHtml(t('social.depot.per_hour', { amount: numeric(fleet.deuteriumPerHour) }))}</small></div><div class="trade-end"><small>${escapeHtml(t('social.depot.holds'))}</small>${countdown(fleet.holdsUntil)}</div>${hours ? `<form class="depot-form" data-fleet="${escapeHtml(fleet.fleetId)}" novalidate>${choiceHtml({ fieldId: `hours-${fleet.fleetId}`, name: 'hours', label: t('social.depot.longer'), empty: t('social.choose'), options: Array.from({ length: hours }, (_, index) => [index + 1, t('social.depot.option', { count: index + 1, amount: Math.ceil(numeric(fleet.deuteriumPerHour) * (index + 1)) })]) })}<button type="submit">${escapeHtml(t('social.depot.supply'))}</button><p class="form-feedback" role="status"></p></form>` : `<p class="idle">${escapeHtml(t('social.depot.longest'))}</p>`}</li>`;
      };
      root.innerHTML = `<section class="panel depot-head"><span class="order-icon">${icon('b-alliance_depot')}</span><div><h2 dir="auto">${escapeHtml(planet.name)} ${place(planet)}</h2><p>${escapeHtml(t('social.depot.about'))}</p></div>${levelChip(depot.level)}</section>
        ${numeric(depot.level) ? `<section class="panel">${panelHead(t('social.depot.guests'), depot.fleets.length)}<p>${escapeHtml(t('social.depot.capacity', { amount: numeric(depot.available) }))}</p>${depot.fleets.length ? `<ul class="trade-list">${depot.fleets.map(guest).join('')}</ul>` : emptyState(t('social.depot.no_guests'))}</section>` : `<section class="panel empty-page">${icon('b-alliance_depot')}<h2>${escapeHtml(t('social.depot.none'))}</h2><p>${escapeHtml(t('social.depot.none_text'))}</p><a class="button secondary" href="/buildings">${escapeHtml(t('social.depot.build'))}</a></section>`}`;
      $$('.depot-form', root).forEach((form) => whenSent(form, async (fields) => {
        const answer = await send(`/api/depot/${id(planet.id)}/supply`, keys.sign({ fleetId: form.dataset.fleet, holdSeconds: numeric(fields.hours.value) * 3600 }));
        keys.done();
        notify({ tone: 'good', id: 'depot', text: t('social.depot.supplied', { amount: numeric(answer.deuterium), time: shortMoment(answer.holdsUntil) }) });
        page.edited = false;
        shell.refresh();
        reload();
      }));
      startCountdowns(root, soon(reloadView));
      // Nothing tells the owner of a depot that an ally has arrived.
      window.clearTimeout(root._depotTimer);
      const lookAgain = () => {
        if (page.edited) root._depotTimer = window.setTimeout(lookAgain, 20000); else reloadView();
      };
      root._depotTimer = window.setTimeout(lookAgain, 20000);
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

