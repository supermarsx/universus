// Keep the live combat nodes and their drafts intact when changing calculators.
  function simulatorPlanners(root, planet, planets, levels) {
    const tabs = [
      ['combat', t('gameplay.simulator.combat')],
      ['expeditions', t('gameplay.simulator.expedition')],
      ['flights', t('gameplay.fleet.summary')],
      ['production', t('gameplay.production.title')]
    ];
    const chosen = wantedTab(root, tabs);
    const combat = [...root.childNodes];
    root.replaceChildren();
    root.innerHTML = tabStrip(t('page.simulator'), tabs, chosen)
      + tabs.map(([name]) => tabPanel(name, chosen, '')).join('');
    $('#panel-combat', root).append(...combat);
    function open(name) {
      const panel = $('#panel-' + name, root);
      if (panel.childNodes.length) return;
      if (name === 'expeditions') {
        panel.innerHTML = expeditionPlanner(planet, planets, levels);
        wireExpedition(panel, planet, planets, levels);
      }
      if (name === 'flights') flightPlanner(panel, planet, planets);
      if (name === 'production') productionPlanner(panel, planet);
    }
    wireTabs($('.tabs', root), tab => {
      root.dataset.tab = tab.dataset.tab;
      playerPaths.select('tab', tab.dataset.tab);
      open(tab.dataset.tab);
    });
    open(chosen);
  }

  async function productionPlanner(panel, planet) {
    const visible = builtOutputs(planet);
    if (!visible.length) {
      panel.innerHTML = emptyState(t('gameplay.simulator.no_output'));
      return;
    }
    panel.classList.add('panel', 'output-dialog');
    loading(panel, t('gameplay.loading'));
    const path = '/api/planets/' + id(planet.id) + '/production-';
    const settings = await captureApi(path + 'settings', { fresh: true });
    if (!panel.isConnected) return;
    if (!settings.ok) return failure(panel, new Error(settings.error), () => productionPlanner(panel, planet));
    panel.innerHTML = productionForm(planet, settings.value, visible);
    const form = $('form', panel);
    form.addEventListener('submit', event => event.preventDefault());
    $('.dialog-actions', form).remove();
    const status = $('[data-result]', form);
    const estimate = $('[data-estimate]', form);
    const balance = $('[data-balance]', form);
    const sync = outputPickers(form);
    const initial = Object.fromEntries(OUTPUT_KEYS.map(k => [k, settings.value[k] ?? 100]));
    const set = values => {
      for (const key of visible) form.elements[key].value = String(values[key] ?? 100);
      sync();
    };
    let revision = 0, timer, baseline, planned;
    const period = document.createElement('select');
    period.setAttribute('aria-label', t('gameplay.duration'));
    period.innerHTML = [1, 8, 24, 72, 168].map(h =>
      `<option value="${h}">${escapeHtml(formatDuration(h * 3600))}</option>`).join('');
    const projection = document.createElement('div');
    status.after(period, projection);
    function paint() {
      if (!baseline || !planned) return;
      estimate.innerHTML = productionEstimate(baseline, planned);
      const hours = Number(period.value);
      projection.innerHTML = '<dl class="plan-facts">' + RESOURCE_NAMES.map(key => {
        const amount = at => escapeHtml(signed(Math.round(at.productionPerHour[key] * hours)));
        return `<div><dt>${icon(key)}${escapeHtml(RESOURCE_LABELS[key]())}</dt><dd>${amount(baseline)} → ${amount(planned)}</dd></div>`;
      }).join('') + '</dl><p class="field-hint">' + escapeHtml(t('gameplay.simulator.rates')) + '</p>';
    }
    period.addEventListener('change', paint);
    async function compare(autoBalance = false) {
      const ticket = ++revision;
      clearTimeout(timer);
      planned = null;
      estimate.replaceChildren();
      projection.replaceChildren();
      status.textContent = t('gameplay.production.pending');
      const read = () => Object.fromEntries(OUTPUT_KEYS.map(k => [k, visible.includes(k) ? Number(form.elements[k].value) : initial[k]]));
      const preview = (values, balance) => captureApi(path + 'preview', { method: 'POST', body: jsonBody({ ...values, autoBalance: balance }) });
      const current = read();
      timer = setTimeout(async () => {
        if (!panel.isConnected) return;
        const first = !baseline && !autoBalance && OUTPUT_KEYS.every(k => current[k] === initial[k]);
        const before = baseline ? { ok: true, value: baseline } : await preview(initial, false);
        if (ticket !== revision || !panel.isConnected) return;
        const after = first ? before : await preview(current, autoBalance);
        if (ticket !== revision || !panel.isConnected) return;
        if (!before.ok || !after.ok) {
          status.textContent = t('gameplay.production.unavailable');
          return;
        }
        baseline = before.value;
        planned = after.value;
        if (autoBalance) set(planned.settings);
        status.textContent = '';
        paint();
      }, 150);
    }
    form.addEventListener('change', event => { if (event.target !== period) compare(); });
    $('[data-full]', form).addEventListener('click', () => { set({}); compare(); });
    $('[data-reset]', form).addEventListener('click', () => { set(initial); compare(); });
    balance?.addEventListener('click', () => compare(true));
    panel.setAttribute('aria-busy', 'false');
    compare();
  }
