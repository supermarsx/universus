  function worldRegistrationForm(world, terms, action, alias) {
    return `<details><summary>${escapeHtml(action)}</summary>
      <form class="stacked-form narrow-form" method="post">
        <label>${escapeHtml(alias)}<input name="username" required minlength="3" maxlength="32" autocomplete="off"></label>
        ${world.invitationOnly ? `<label>${escapeHtml(t('prizes.invitation'))}<input name="invitation" maxlength="256" required autocomplete="off"></label>` : ''}
        <div class="button-row"><a href="/terms" target="_blank" rel="noopener">${escapeHtml(t('shell.terms'))}</a>
          <a href="/privacy-policy" target="_blank" rel="noopener">${escapeHtml(t('shell.privacy'))}</a></div>
        <label><input type="checkbox" name="accept" required> ${escapeHtml(t('prizes.terms'))}</label>
        <label><input type="checkbox" name="age" required> ${escapeHtml(t('prizes.age', { age: terms.minimumAge }))}</label>
        <button type="submit">${escapeHtml(action)}</button>
      </form></details>`;
  }

  function worldRegistrationBody(world, terms, fields) {
    return {
      universeId: world.universeId, seasonId: world.seasonId ?? world.season?.id ?? 0, username: fields.username.value.trim(),
      invitationToken: fields.invitation?.value.trim() || null,
      terms: { acceptTerms: fields.accept.checked, confirmAge: fields.age.checked, termsVersion: terms.version, minimumAge: terms.minimumAge }
    };
  }

  // Joining creates a fresh player. Entering explicitly switches this browser's session.
  function seasonWorldCard(world, terms) {
    const season = world.season;
    const when = [season.startsAtUnix, season.endsAtUnix].map(n => formatDateTime(n * 1000)).join(' – ');
    const action = world.preregistration ? t('prizes.prejoin') : t('prizes.join');
    const play = t('prizes.enter', { name: world.username });
    const fee = season.price > 0 && (!world.joined || world.access === 'pass')
      ? t('prizes.pass', { amount: formatNumber(season.price) }) : '';
    const status = world.review === 'pending' ? t('prizes.pending') : world.review === 'rejected' ? t('prizes.refused')
      : world.joined && !world.canEnter ? t('prizes.waiting') : !world.joined && world.approvalRequired ? t('prizes.approval') : '';
    return `<article class="season-entry" data-world="${Number(world.universeId)}">
      <div class="panel-heading"><h3>${escapeHtml(world.name)} · ${escapeHtml(season.name)}</h3>
        ${statusChip('×' + formatNumber(world.speed))}${!season.price ? statusChip(t('shell.free'), 'good') : ''}</div>
      <p class="field-hint">${escapeHtml(when)}</p>
      ${season.description ? `<p>${escapeHtml(season.description)}</p>` : ''}
      ${status ? statusChip(status) : ''}${fee ? `<p class="field-hint">${escapeHtml(fee)}</p>` : ''}
      ${season.ended ? `<p>${escapeHtml(t('shell.ended'))}</p>` : ''}
      ${world.canEnter ? `<button type="button" data-play>${escapeHtml(play)}</button>` : ''}
      ${world.canJoin ? worldRegistrationForm(world, terms, action, t('prizes.alias')) : ''}
      <p role="status" class="form-feedback"></p></article>`;
  }

  async function showSeasonWorlds(root) {
    const area = $('[data-season-worlds]', root);
    if (!area || meta('staff-view')) return;
    const endpoint = '/api/achievements/worlds';
    const back = '/achievements?tab=seasons';
    try {
      const info = await api(endpoint, { fresh: true, cache: 'no-store' });
      if (!area.isConnected) return;
      const { worlds, terms, eligible, transfersEnabled, isSeasonPlayer } = info;
      const intro = isSeasonPlayer ? t('prizes.seasonal') : !eligible ? t('prizes.verified') : t('prizes.intro');
      area.innerHTML = `<section class="panel season-worlds"><div class="panel-heading"><h2>${escapeHtml(t('prizes.worlds'))}</h2><a class="button secondary compact-button" href="/lobby">${escapeHtml(t('page.lobby'))}</a></div>
        ${intro ? `<p>${escapeHtml(intro)}</p>` : ''}
        ${eligible && !worlds.length ? `<p class="field-hint">${escapeHtml(t('prizes.empty'))}</p>` : ''}
        ${worlds.map(world => seasonWorldCard(world, terms)).join('')}
        ${transfersEnabled ? '' : `<p class="field-hint">${escapeHtml(t('prizes.local'))}</p>`}
      </section>`;
      const transfer = $('[data-season-transfer]', root);
      if (transfer) {
        transfer.replaceChildren();
        if (transfersEnabled) showPrizeTransfer(root);
      }
      for (const world of worlds) {
        const card = $(`[data-world="${Number(world.universeId)}"]`, area);
        const form = $('form', card), play = $('[data-play]', card);
        const run = (button, task) => withButtonLock(button, async () => {
          feedback(card, '');
          try { await task(); }
          catch (error) {
            feedback(card, ({season_duplicate: t('prizes.duplicate'), season_unavailable: t('prizes.unavailable')})[error.code] || error.message, true);
          }
        });
        form?.addEventListener('submit', event => {
          event.preventDefault();
          const fields = form.elements;
          const body = worldRegistrationBody(world, terms, fields);
          run($('[type="submit"]', form), async () => {
            if (await withIdentity(() => send(endpoint + '/join', body), back)) await showSeasonWorlds(root);
          });
        });
        play?.addEventListener('click', () => run(play, async () => {
          if (!await confirmAction({ title: world.season.name, text: t('prizes.switch', { name: world.username, world: world.name }), confirm: play.textContent })) return;
          if (await withIdentity(() => send(endpoint + '/enter', { universeId: world.universeId }), back)) leaveSession('/overview');
        }));
      }
      finish(area);
    } catch (error) { failure(area, error, () => showSeasonWorlds(root)); }
  }
