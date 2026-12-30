
  // --- Vacation -------------------------------------------------------------

  const VACATION_MINIMUM = 48 * 60 * 60;
  const VACATION_STARTS = [
    ['now', 'account.vacation.now'], ['1', 'account.vacation.tomorrow'], ['2', 'account.vacation.two_days'],
    ['7', 'account.vacation.week'], ['random', 'account.vacation.random']
  ];
  const VACATION_LENGTHS = [['day', 3], ['week', 1], ['week', 4], ['month', 2]];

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

  /** Calendar steps preserve local clock time across daylight saving changes. */
  function vacationReturn(start, unit, count) {
    const date = new Date(start * 1000);
    if (unit === 'month') {
      const month = date.getMonth() + count;
      const last = new Date(date.getFullYear(), month + 1, 0).getDate();
      date.setMonth(month, Math.min(date.getDate(), last));
    } else {
      date.setDate(date.getDate() + count * (unit === 'week' ? 7 : 1));
    }
    return date.getTime() / 1000;
  }

  function vacationDelay(state) {
    if (state?.active || state?.pendingReason !== 'incoming_attack' || !state.pendingUntil) return '';
    return t('gameplay.vacation.attack_pending', { time: formatDateTime(state.pendingUntil * 1000) });
  }

  function vacationAttackRule(state) {
    if (state.active || !(state.attackWindowMinutes > 0 && state.maxPendingMinutes > 0)) return '';
    return t('gameplay.vacation.attack_rule', {
      window: formatDuration(state.attackWindowMinutes * 60),
      delay: formatDuration(state.maxPendingMinutes * 60)
    });
  }

  function vacationSchedule(state, over) {
    const text = (key, values) => escapeHtml(t(key, values));
    const { active, scheduledStartAt: start, scheduledEndAt: end, scheduleBlocked } = state;
    if (!active && state.enabled === false) {
      if (!start && !end && !scheduleBlocked) return '';
      return `<section class="panel vacation-schedule">
        <h2>${text('gameplay.vacation.schedule')}</h2>
        ${start ? `<p>${text('gameplay.vacation.planned_start')} ${moment(start)}</p>` : ''}
        ${end ? `<p>${text('gameplay.vacation.planned_end')} ${moment(end)}</p>` : ''}
        <form method="post">
          <button type="submit" class="secondary" value="clear">${text('gameplay.vacation.clear')}</button>
          <p class="form-feedback" role="status"></p>
        </form></section>`;
    }
    const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
    const pending = vacationDelay(state);
    const rule = vacationAttackRule(state);
    const warning = pending || (state.incomingAttack && rule ? `${t('gameplay.vacation.attack_incoming')} ${rule}` : '');
    const status = scheduleBlocked && !pending
      ? `<p class="callout">${text(start ? 'gameplay.vacation.waiting' : 'gameplay.vacation.missed')}</p>`
      : '';
    const input = (name, label, value, minimum) => `<div class="field"><label for="vacation-${name}">${text(label)}</label>
      <input type="datetime-local" name="${name}" id="vacation-${name}" aria-describedby="vacation-zone" min="${vacationLocal(Math.ceil(minimum / 60) * 60)}" value="${vacationLocal(value)}"></div>`;
    const now = serverNow() / 1000;
    const starts = VACATION_STARTS.filter(([key]) => key !== 'now' || !pending).map(([key, label]) =>
      `<button type="button" class="secondary compact-button" data-vacation-start="${key}" aria-pressed="false" aria-controls="vacation-startAt">${text(label)}</button>`);
    const lengths = VACATION_LENGTHS.map(([unit, count], index) => {
      const label = new Intl.NumberFormat(language, { style: 'unit', unit, unitDisplay: 'long' }).format(count);
      return `<button type="button" class="secondary compact-button" data-vacation-length="${index}" aria-controls="vacation-endAt">${escapeHtml(label)}</button>`;
    });
    return `<section class="panel vacation-schedule">
      <h2>${text('gameplay.vacation.schedule')}</h2>
      ${warning ? `<p class="callout plan-hint is-error" role="alert">${icon('warning')}<span>${escapeHtml(warning)} <a href="/fleet">${text('page.fleet')}</a></span></p>` : rule ? `<p class="field-hint">${escapeHtml(rule)}</p>` : ''}
      ${status}
      ${start ? `<p>${text('gameplay.vacation.planned_start')} ${moment(start)}</p>` : ''}
      ${end ? `<p>${text('gameplay.vacation.planned_end')} ${moment(end)}</p>` : ''}
      <form method="post" novalidate>
        <p id="vacation-zone">${text('gameplay.vacation.zone', { zone })}</p>
        ${active ? '' : `<div class="vacation-lengths vacation-starts" role="group" aria-labelledby="vacation-start-label">
          <p id="vacation-start-label" class="field-hint">${text('account.vacation.choose_start')}</p>
          <div class="button-row">${starts.join('')}</div>
        </div>`}
        <div class="field-grid">
          ${active ? '' : input('startAt', 'gameplay.vacation.start_time', start, now + 1)}
          ${input('endAt', active ? 'gameplay.vacation.end_time' : 'gameplay.vacation.optional_end', end, active ? Math.max(now + 1, state.earliestEndAt) : now + VACATION_MINIMUM)}
        </div>
        <div class="vacation-lengths" role="group" aria-labelledby="vacation-length-label">
          <p id="vacation-length-label" class="field-hint">${text(active ? 'gameplay.vacation.from_now' : 'gameplay.vacation.from_start')}</p>
          <div class="button-row">${lengths.join('')}</div>
        </div>
        ${active ? '' : `<p class="field-hint">${text('gameplay.vacation.plan_hint')}</p>`}
        <div class="button-row">
          <button type="submit" value="save">${text('gameplay.vacation.save')}</button>
          ${start || end || scheduleBlocked ? `<button type="submit" class="secondary" value="clear">${text('gameplay.vacation.clear')}</button>` : ''}
          ${pending ? '' : `<button type="submit" class="secondary" id="vacation-switch" value="manual"${active && !over ? refusal(t('tooltips.vacation_wait', { time: shortMoment(state.earliestEndAt) })) : ''}>${text(active ? 'gameplay.vacation.end' : 'gameplay.vacation.start')}</button>`}
        </div>
        <p class="form-feedback" role="status"></p>
      </form></section>`;
  }

  async function showSitting(root, vacationEnabled, secret = '') {
    if (meta('staff-view')) return;
    const endpoint = '/api/account/sitting';
    const result = await captureApi(endpoint, { fresh: true });
    if (!result.ok || !root.isConnected) return;
    const state = result.value;
    const canStart = vacationEnabled && state.vacation;
    const panel = $('[data-sitting]', root);
    if (!panel || (!state.enabled && !state.grants.length)) return;
    const text = (key, values) => escapeHtml(t('gameplay.sit.' + key, values));
    const sites = grant => grant.sites.map(p => `<option value="${numeric(p.id)}">${place(p)}</option>`).join('');
    const form = (action, label, content = '', id = 0) => `<form method="post" class="toolbar" data-sit="${action}" data-grant="${id}">
      ${content}<button class="secondary compact-button" type="submit">${label}</button></form>`;
    panel.hidden = false;
    panel.innerHTML = `<h2>${text('title')}</h2>
      <p>${text('about', { hours: state.hours, days: state.cooldown })}</p>
      <p class="field-hint">${[canStart && text('vacation'),state.deploy && text('deploy')].filter(Boolean).join(' · ')}</p>
      ${secret ? `<label class="field">${text('share')}<input readonly value="${escapeHtml(secret)}" autocomplete="off"></label>` : ''}
      ${state.grants.map(g => `<section class="panel"><h3>${escapeHtml(g.peer)} · ${text(g.active ? 'active' : 'pending')}</h3>
        <p>${moment(g.until)} · ${text('actions',{count:g.deployments + g.vacations})}</p>
        ${!g.owner && g.active && canStart ? form('vacation', text('vacation'), '', g.id) : ''}
        ${!g.owner && g.active && state.deploy && g.sites.length > 1 ? form('deploy', text('deploy'),
          `<label>${text('from')}<select name="origin">${sites(g)}</select></label>
           <label>${text('to')}<select name="destination">${sites(g)}</select></label>
           <label>${text('speed')}<select name="speed">${[10,20,30,40,50,60,70,80,90,100].map(n=>`<option value="${n}">${n}%</option>`).join('')}</select></label>`,g.id) : ''}
        ${form('end',text('end'),'',g.id)}</section>`).join('')}
      ${!state.eligible ? `<p>${text('sitting_unavailable')}</p>` : state.enabled && !state.grants.length ?
        form('invite',text('invite'),`<label>${text('name')}<input name="player" required maxlength="32" autocomplete="off"></label>
          <label>${text('password')}<input name="password" type="password" required autocomplete="current-password"></label>`) +
        form('accept',text('accept'),`<label>${text('code')}<input required name="code" maxlength="32" minlength="32" autocomplete="off"></label>`) : ''}
      <p class="form-feedback" role="status"></p>`;
    for (const f of $$('form', panel)) f.addEventListener('submit', event => {
      event.preventDefault();
      withButtonLock($('button', f), async () => {
        const action = f.dataset.sit;
        const fields = f.elements;
        const task = { action };
        if (action === 'invite') task.player = fields.player.value.trim();
        else if (action === 'accept') task.code = fields.code.value.trim();
        else task.grant = Number(f.dataset.grant);
        if (action === 'deploy') {
          Object.assign(task,{origin:Number(fields.origin.value),destination:Number(fields.destination.value),speed:Number(fields.speed.value)});
          if (task.origin === task.destination) return feedback(panel,text('sitting_fleet'),true);
          task.command = crypto.randomUUID().replaceAll('-', '');
        }
        if (['deploy','vacation','end'].includes(action) && !await confirmAction({title:text('title'),text:text(action),confirm:text(action)})) return;
        try {
          const answer = await send(endpoint, { task, password: fields.password?.value });
          if (panel.isConnected) await showSitting(root, vacationEnabled, answer.code || '');
        } catch (error) {
          const key = 'gameplay.sit.' + error.code;
          feedback(panel, texts[key] || error.message, true);
        } finally { if (fields.password) fields.password.value = ''; }
      });
    });
  }

  async function loadVacation(root) {
    const reload = () => loadVacation(root);
    loading(root, t('gameplay.loading'));
    try {
      const [state, fleets] = await Promise.all([api('/api/account/vacation'), api('/api/fleet')]);
      const flying = fleets.filter(isFlying).length;
      const over = state.active && numeric(state.earliestEndAt) * 1000 <= serverNow();
      const disabled = state.enabled === false;
      const effects = [
        ['check', t('gameplay.vacation.effect_attack')], ['clock', t('gameplay.vacation.effect_production')],
        ['fleet', t('gameplay.vacation.effect_fleets')], ['lock', t('gameplay.vacation.effect_length')]
      ];
      root.innerHTML = `<section class="panel vacation-panel"><span class="order-icon">${icon('vacation')}</span><div><h2>${escapeHtml(state.active ? t('gameplay.vacation.on') : t('gameplay.vacation.off'))}</h2>
        ${state.active ? `<p>${escapeHtml(t('gameplay.vacation.since'))} ${moment(state.startedAt)}</p><p>${over ? escapeHtml(t('gameplay.vacation.can_end')) : `${escapeHtml(t('gameplay.vacation.earliest'))} ${moment(state.earliestEndAt)}`}</p>` : disabled ? '' : `<p>${escapeHtml(t('gameplay.vacation.text'))}</p>`}
        ${disabled ? `<p role="status">${escapeHtml(t('refusals.vacation_disabled'))}</p>` : ''}
        ${disabled && !state.active ? '' : `<ul class="fact-list">${effects.map(([symbol, text]) => `<li>${icon(symbol)}<span>${escapeHtml(text)}</span></li>`).join('')}</ul>`}
        ${!disabled && !state.active && flying ? `<p class="plan-hint is-error">${icon('warning')}<span>${escapeHtml(t('gameplay.vacation.fleets', { count: flying }))} <a href="/fleet">${escapeHtml(t('page.fleet'))}</a></span></p>` : ''}
        </div></section>${vacationSchedule(state, over)}<section class="panel" data-sitting hidden></section>`;
      showSitting(root, !disabled);
      const form = $('.vacation-schedule form', root);
      if (!form) { finish(root); return; }
      let immediate = false;
      let duration = null;
      let presetReturn = '';
      function selectStart(key) {
        immediate = key === 'now';
        for (const button of $$('[data-vacation-start]', form)) button.setAttribute('aria-pressed', String(button.dataset.vacationStart === key));
        const save = $('[value="save"]', form);
        save.textContent = t(immediate ? 'gameplay.vacation.start' : 'gameplay.vacation.save');
        const manual = $('#vacation-switch', form);
        if (manual) manual.hidden = immediate;
      }

      function setLength(index, now) {
        const start = state.active ? null : vacationTime(form.elements.startAt, state.scheduledStartAt);
        if (start !== null && !(start > now)) {
          feedback(form, t('refusals.invalid_vacation_schedule'), true);
          form.elements.startAt.focus();
          return;
        }
        const field = form.elements.endAt;
        field.value = vacationLocal(vacationReturn(start ?? now, ...VACATION_LENGTHS[index]));
        field.dispatchEvent(new Event('input', { bubbles: true }));
        duration = index;
        presetReturn = field.value;
        feedback(form, `${t('gameplay.vacation.end_time')} ${formatDateTime(vacationTime(field, state.scheduledEndAt) * 1000)}`);
      }

      form.addEventListener('click', (event) => {
        const button = event.target.closest('[data-vacation-start], [data-vacation-length]');
        if (!button) return;
        const now = serverNow() / 1000;
        const key = button.dataset.vacationStart;
        if (!key) return setLength(button.dataset.vacationLength, now);
        if (state.active || (key === 'now' && vacationDelay(state))) return;
        const field = form.elements.startAt;
        const days = key === 'random' ? 1 + Math.floor(Math.random() * 7) : Number(key);
        field.value = key === 'now' ? '' : vacationLocal(vacationReturn(now, 'day', days));
        field.dispatchEvent(new Event('input', { bubbles: true }));
        selectStart(key);
        if (duration !== null && form.elements.endAt.value === presetReturn) setLength(duration, now);
        const label = immediate ? t('account.vacation.now') : formatDateTime(vacationTime(field, state.scheduledStartAt) * 1000);
        feedback(form, `${t('account.vacation.choose_start')} ${label}`);
      });
      form.addEventListener('input', event => {
        if (event.target === form.elements.startAt) selectStart(null);
        if (event.target === form.elements.endAt) duration = null;
        feedback(form, '');
      });
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        const action = event.submitter?.value || 'save';
        if (disabled && !state.active && action !== 'clear') return;
        const manual = action === 'manual' || (action === 'save' && immediate);
        if (manual && ((state.active && !over) || vacationDelay(state))) return;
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
          let result;
          if (manual) {
            if (!state.active) {
              const end = plan.endAt ? ` ${t('gameplay.vacation.planned_end')} ${formatDateTime(plan.endAt * 1000)}` : '';
              const warning = state.incomingAttack && vacationAttackRule(state);
              const text = [warning && t('gameplay.vacation.attack_incoming'), warning, t('gameplay.vacation.confirm_text') + end].filter(Boolean).join(' ');
              if (!await confirmAction({ title: t('gameplay.vacation.confirm_title'), text, confirm: t('gameplay.vacation.start') })) return;
            }
            result = await send(`/api/account/vacation/${state.active ? 'end' : 'start'}`, plan.endAt ? { endAt: plan.endAt } : {});
            message = state.active ? t('gameplay.vacation.ended') : t('gameplay.vacation.started');
          } else {
            result = await api('/api/account/vacation/schedule', { method: 'PUT', body: jsonBody(plan) });
            message = action === 'clear' ? t('gameplay.vacation.cleared') : t('gameplay.vacation.saved');
          }
          const pending = vacationDelay(result);
          notify({ tone: pending ? 'warn' : 'good', id: 'vacation', text: pending || message });
          shell.refresh();
          await reload();
        });
      });
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }
