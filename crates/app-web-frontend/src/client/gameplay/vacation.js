
  // --- Vacation -------------------------------------------------------------

  async function loadVacation(root) {
    const reload = () => loadVacation(root);
    loading(root, t('gameplay.loading'));
    try {
      const [state, fleets] = await Promise.all([api('/api/account/vacation'), api('/api/fleet')]);
      const flying = fleets.filter(isFlying).length;
      const over = state.active && numeric(state.earliestEndAt) * 1000 <= serverNow();
      const effects = [
        ['check', t('gameplay.vacation.effect_attack')], ['clock', t('gameplay.vacation.effect_production')],
        ['fleet', t('gameplay.vacation.effect_fleets')], ['lock', t('gameplay.vacation.effect_length')]
      ];
      root.innerHTML = `<section class="panel vacation-panel"><span class="order-icon">${icon('vacation')}</span><div><h2>${escapeHtml(state.active ? t('gameplay.vacation.on') : t('gameplay.vacation.off'))}</h2>
        ${state.active ? `<p>${escapeHtml(t('gameplay.vacation.since'))} ${moment(state.startedAt)}</p><p>${over ? escapeHtml(t('gameplay.vacation.can_end')) : `${escapeHtml(t('gameplay.vacation.earliest'))} ${moment(state.earliestEndAt)}`}</p>` : `<p>${escapeHtml(t('gameplay.vacation.text'))}</p>`}
        <ul class="fact-list">${effects.map(([symbol, text]) => `<li>${icon(symbol)}<span>${escapeHtml(text)}</span></li>`).join('')}</ul>
        ${!state.active && flying ? `<p class="plan-hint is-error">${icon('warning')}<span>${escapeHtml(t('gameplay.vacation.fleets', { count: flying }))} <a href="/fleet">${escapeHtml(t('page.fleet'))}</a></span></p>` : ''}
        <button type="button" id="vacation-switch"${state.active && !over ? refusal(t('tooltips.vacation_wait', { time: shortMoment(state.earliestEndAt) })) : ''}>${escapeHtml(state.active ? t('gameplay.vacation.end') : t('gameplay.vacation.start'))}</button></div></section>`;
      const button = $('#vacation-switch', root);
      button.addEventListener('click', () => withButtonLock(button, async () => {
        if (!state.active && !await confirmAction({ title: t('gameplay.vacation.confirm_title'), text: t('gameplay.vacation.confirm_text'), confirm: t('gameplay.vacation.start') })) return;
        try {
          await send(`/api/account/vacation/${state.active ? 'end' : 'start'}`);
          notify({ tone: 'good', id: 'vacation', text: state.active ? t('gameplay.vacation.ended') : t('gameplay.vacation.started') });
        } catch (error) { return notify({ tone: 'danger', id: 'vacation', text: error.message }); }
        shell.refresh();
        reload();
      }));
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }
