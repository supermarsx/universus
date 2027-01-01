  // A row reserves resources for the other rows, regardless of build priority.
  function bulkPlan(rows, present, slots) {
    const total = Object.fromEntries(STOCKS.map(key => [key, 0]));
    let seconds = 0;
    let reason = '';
    const items = [];
    for (const { option, units, quantity } of rows) {
      if (quantity === 0) continue;
      reason ||= unitBlock(units, quantity);
      if (!Number.isSafeInteger(quantity) || quantity <= 0) continue;
      items.push({ shipType: option.shipType, quantity });
      for (const key of STOCKS) total[key] += numeric(option[key]) * quantity;
      seconds += numeric(option.buildTimeSeconds) * quantity;
    }
    if (items.length > slots) reason ||= t('social.bulk.full');
    if (STOCKS.some(key => total[key] > present[key])) reason ||= t('forecast.resources_short');
    return { items, total, seconds, reason };
  }

  function bulkTable(keys, byKey, held, context, title) {
    if (!keys.length) return emptyState(t('gameplay.shipyard.nothing_open'));
    const rows = keys.map(key => {
      const have = held.get(key) || 0;
      const units = unitLimits(byKey.get(key), have, context);
      const name = unitName(key);
      return `<tr data-bulk-key="${escapeHtml(key)}">
        <th scope="row">${icon('u-' + key)} ${escapeHtml(name)}<small>${escapeHtml(t('gameplay.overview.stationed'))} · ${formatNumber(have)}</small>
        <button type="button" class="link-button" data-first aria-label="${escapeHtml(t('social.bulk.first') + ' · ' + name)}">${escapeHtml(t('social.bulk.first'))}</button></th>
        <td>${unitQuantityButtons(name, 0, units)}</td>
        <td data-line></td></tr>`;
    }).join('');
    return `<form class="panel bulk-form" method="post" novalidate>
      <div class="button-row">${[['half', t('social.bulk.half')], ['double', t('social.bulk.double')], ['clear', t('social.bulk.clear')]].map(([action, label]) => `<button type="button" class="compact-button secondary" data-scale="${action}">${escapeHtml(label)}</button>`).join('')}</div>
      <table aria-label="${escapeHtml(title)}"><thead><tr><th>${escapeHtml(title)}</th><th>${escapeHtml(t('social.bulk.quantity'))}</th><th>${escapeHtml(t('social.bulk.price'))}</th></tr></thead><tbody>${rows}</tbody></table>
      <div class="bulk-review"><div data-total aria-live="polite"></div><button type="submit" disabled>${escapeHtml(t('social.bulk.submit'))}</button></div>
      <p class="form-feedback" role="status"></p></form>`;
  }

  function wireBulk(root, byKey, held, context, stock, reload) {
    if (root._bulkTimer === undefined) whenLeft(root, () => clearInterval(root._bulkTimer));
    clearInterval(root._bulkTimer);
    root._bulkTimer = null;
    const form = $('.bulk-form', root);
    if (!form) return;
    const submit = $('[type="submit"]', form);
    const rows = $$('[data-bulk-key]', form).map(row => {
      const key = row.dataset.bulkKey;
      const option = byKey.get(key);
      const units = unitLimits(option, held.get(key) || 0, context);
      const input = $('input', row);
      wireUnitQuantity(row, input, units);
      return { row, option, units, input };
    });
    const until = unitQueueUntil(context.queue);
    const waiting = context.queue.filter(order => order.status === 'waiting').length;
    const slots = Math.max(0, (rows[0].option.maxWaitingOrders ?? 0) - waiting + (context.queue.length ? 0 : 1));
    const show = (node, html) => {
      if (node.dataset.last === html) return;
      node.dataset.last = html;
      node.innerHTML = html;
    };
    let reviewKey;
    function update() {
      const outlook = outlookFor(stock) ?? outlookOf(stock.place, {});
      const now = serverNow();
      const present = Object.fromEntries(STOCKS.map(key => [key, Math.floor(stockAt(outlook, key, now))]));
      for (const entry of rows) entry.quantity = entry.input.validity.badInput ? NaN : Number(entry.input.value);
      const plan = bulkPlan(rows, present, slots);
      if (outlook.onVacation) plan.reason = t('refusals.on_vacation');
      for (const { row, input, option, quantity, units } of rows) {
        const count = Number.isSafeInteger(quantity) && quantity > 0 ? quantity : 0;
        const remaining = Object.fromEntries(STOCKS.map(key => [key, present[key] - plan.total[key] + count * numeric(option[key])]));
        const most = mostUnits(option, remaining, units);
        showUnitMax($('[data-most]', row), unitName(option.shipType), most, most ? '' : units.reason || t('tooltips.unit_short'));
        const why = quantity === 0 ? units.reason : unitBlock(units, quantity);
        input.setAttribute('aria-invalid', String(Boolean(why && !input.disabled)));
        const cost = Object.fromEntries(STOCKS.map(key => [key, numeric(option[key]) * (count || 1)]));
        show($('[data-line]', row), why ? escapeHtml(why) : `${count ? '' : '<small>1 ×</small>'}${costList(cost, remaining)}${escapeHtml(formatDuration(option.buildTimeSeconds * (count || 1)))}`);
      }
      // The clock updates the finish label independently. Avoid replacing
      // the polite summary every second when only that timestamp changes.
      const key = JSON.stringify([plan.items.length, plan.total, plan.seconds, plan.reason,
        STOCKS.map(name => Math.max(0, plan.total[name] - present[name])), showOrderEndTime()]);
      if (key !== reviewKey) {
        reviewKey = key;
        show($('[data-total]', form), `${escapeHtml(t('social.bulk.slots', { used: plan.items.length, free: slots }))}
          ${plan.items.length ? unitTotals(plan.total, plan.seconds, present, until) : ''}${plan.reason ? `<strong>${escapeHtml(plan.reason)}</strong>` : ''}`);
      }
      submit.disabled = Boolean(plan.reason || !plan.items.length || meta('staff-view'));
      return plan.items;
    }
    form.addEventListener('input', update);
    form.addEventListener('click', event => {
      const button = event.target.closest('button');
      if (!button) return;
      if (button.hasAttribute('data-first')) {
        const index = rows.findIndex(entry => entry.row.contains(button));
        const [entry] = rows.splice(index, 1);
        rows.unshift(entry);
        $('tbody', form).prepend(entry.row);
        button.focus();
      }
      const scale = button.dataset.scale;
      if (!scale) return;
      for (const { input, units } of rows) {
        const n = Math.max(0, Math.floor(Number(input.value)));
        input.value = (scale === 'double' ? Math.min(units.max, 2 * n) : scale === 'half' ? Math.floor(n / 2) : 0) || '';
        input.dispatchEvent(new Event('input'));
      }
      update();
    });
    form.addEventListener('submit', event => {
      event.preventDefault();
      const items = update();
      if (submit.disabled) return;
      withButtonLock(submit, async () => {
        form.inert = true;
        try {
          await sendOnce('/api/shipyard/build', { planetId: stock.planet, items });
        } catch (error) {
          feedback(form, error.message, true);
          return;
        } finally { form.inert = false; }
        for (const { input } of rows) input.value = '';
        update();
        notify({ tone: 'good', id: 'order', text: t('social.bulk.done') });
        shell.refresh();
        reload();
      });
    });
    update();
    root._bulkTimer = setInterval(() => { if (!document.hidden && !form.closest('[hidden]')) update(); }, 1000);
  }
