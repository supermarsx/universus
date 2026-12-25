
  // --- Vacation -------------------------------------------------------------

  const VACATION_MINIMUM = 48 * 60 * 60;

  /** datetime-local has no offset. Use the offset on the chosen date, including summer time. */
  function vacationLocal(unix) {
    if (!unix) return '';
    const date = new Date(unix * 1000);
    return new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
  }

  function vacationTime(input, original) {
    if (input.validity.badInput) return NaN;
    if (!input.value) return null;
    // Keep an unchanged instant, even in a repeated hour or with seconds.
    if (original && vacationLocal(original) === input.value) return original;
    const unix = Date.parse(input.value) / 1000;
    // The browser may silently move a nonexistent local time an hour forward.
    return Number.isFinite(unix) && vacationLocal(unix) === input.value ? unix : NaN;
  }

  function vacationPlan(state, form, immediate, now) {
    const startAt = state.active || immediate ? null : vacationTime(form.elements.startAt, state.scheduledStartAt);
    const endAt = vacationTime(form.elements.endAt, state.scheduledEndAt);
    const earliest = state.active ? state.earliestEndAt : (startAt ?? now) + VACATION_MINIMUM;
    if (!state.active && !immediate && !(startAt > now)) return { invalid: form.elements.startAt };
    if ((state.active && endAt === null) || (endAt !== null && !(endAt > now && endAt >= earliest))) {
      return { invalid: form.elements.endAt };
    }
    return { startAt, endAt };
  }

  function vacationSchedule(state, over) {
    const text = (key, values) => escapeHtml(t(key, values));
    const { active, scheduledStartAt: start, scheduledEndAt: end, scheduleBlocked } = state;
    const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
    const status = scheduleBlocked
      ? `<p class="callout">${text(start ? 'gameplay.vacation.waiting' : 'gameplay.vacation.missed')}</p>`
      : '';
    const input = (name, label, value, minimum) => `<div class="field"><label for="vacation-${name}">${text(label)}</label>
      <input type="datetime-local" name="${name}" id="vacation-${name}" aria-describedby="vacation-zone" min="${vacationLocal(Math.ceil(minimum / 60) * 60)}" value="${vacationLocal(value)}"></div>`;
    const now = serverNow() / 1000;
    return `<section class="panel vacation-schedule">
      <h2>${text('gameplay.vacation.schedule')}</h2>
      ${status}
      ${start ? `<p>${text('gameplay.vacation.planned_start')} ${moment(start)}</p>` : ''}
      ${end ? `<p>${text('gameplay.vacation.planned_end')} ${moment(end)}</p>` : ''}
      <form method="post" novalidate>
        <p id="vacation-zone">${text('gameplay.vacation.zone', { zone })}</p>
        <div class="field-grid">
          ${active ? '' : input('startAt', 'gameplay.vacation.start_time', start, now + 1)}
          ${input('endAt', active ? 'gameplay.vacation.end_time' : 'gameplay.vacation.optional_end', end, active ? Math.max(now + 1, state.earliestEndAt) : now + VACATION_MINIMUM)}
        </div>
        ${active ? '' : `<p class="field-hint">${text('gameplay.vacation.plan_hint')}</p>`}
        <div class="button-row">
          <button type="submit" value="save">${text('gameplay.vacation.save')}</button>
          ${start || end || scheduleBlocked ? `<button type="submit" class="secondary" value="clear">${text('gameplay.vacation.clear')}</button>` : ''}
          <button type="submit" class="secondary" id="vacation-switch" value="manual"${active && !over ? refusal(t('tooltips.vacation_wait', { time: shortMoment(state.earliestEndAt) })) : ''}>${text(active ? 'gameplay.vacation.end' : 'gameplay.vacation.start')}</button>
        </div>
        <p class="form-feedback" role="status"></p>
      </form></section>`;
  }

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
        </div></section>${vacationSchedule(state, over)}`;
      const form = $('.vacation-schedule form', root);
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        const action = event.submitter?.value || 'save';
        const manual = action === 'manual';
        if (manual && state.active && !over) return;
        const plan = action === 'clear' || (manual && state.active)
          ? { startAt: null, endAt: null }
          : vacationPlan(state, form, manual, serverNow() / 1000);
        if (plan.invalid) {
          feedback(form, t('refusals.invalid_vacation_schedule'), true);
          plan.invalid.focus();
          return;
        }
        submitForm(form, '', async () => {
          let message;
          if (manual) {
            if (!state.active) {
              const end = plan.endAt ? ` ${t('gameplay.vacation.planned_end')} ${formatDateTime(plan.endAt * 1000)}` : '';
              if (!await confirmAction({ title: t('gameplay.vacation.confirm_title'), text: t('gameplay.vacation.confirm_text') + end, confirm: t('gameplay.vacation.start') })) return;
            }
            await send(`/api/account/vacation/${state.active ? 'end' : 'start'}`, plan.endAt ? { endAt: plan.endAt } : {});
            message = state.active ? t('gameplay.vacation.ended') : t('gameplay.vacation.started');
          } else {
            await api('/api/account/vacation/schedule', { method: 'PUT', body: jsonBody(plan) });
            message = action === 'clear' ? t('gameplay.vacation.cleared') : t('gameplay.vacation.saved');
          }
          notify({ tone: 'good', id: 'vacation', text: message });
          shell.refresh();
          await reload();
        });
      });
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }
