
  // --- Research -------------------------------------------------------------

  const TECH_GROUPS = [
    [() => t('gameplay.research.basic'), ['energy_technology', 'laser_technology', 'ion_technology', 'hyperspace_technology', 'plasma_technology']],
    [() => t('gameplay.research.drives'), ['combustion_drive', 'impulse_drive', 'hyperspace_drive']],
    [() => t('gameplay.research.combat'), ['weapons_technology', 'shielding_technology', 'armour_technology']],
    [() => t('gameplay.research.advanced'), null]
  ];
  let researchTab = 'list';
  let treeChoice = '';

  const researchGains = {
    combustion_drive: [10, 'gameplay.levels.speedMultiplier'],
    impulse_drive: [20, 'gameplay.levels.speedMultiplier'],
    hyperspace_drive: [30, 'gameplay.levels.speedMultiplier'],
    weapons_technology: [10, 'gameplay.spec.attack'],
    shielding_technology: [10, 'gameplay.spec.shield'],
    armour_technology: [10, 'gameplay.spec.integrity']
  };

  const reportSections = [['page.fleet', 2], ['page.defences', 4], ['page.buildings', 7], ['page.research', 10]];

  function researchLevelNote(key) {
    if (researchGains[key]) return t('gameplay.benefit.base');
    const hint = {
      computer_technology: 'gameplay.benefit.slots',
      intergalactic_research_network: 'gameplay.benefit.network',
      energy_technology: 'gameplay.benefit.reactor',
      espionage_technology: 'gameplay.research.spy_example'
    }[key];
    return t(hint || 'gameplay.benefit.unlock');
  }

  // The same bonuses as the card, expressed as totals for each quoted level.
  function researchLevelRows(levels, key, nodes) {
    if (!levels?.length) return levels;
    const { direct } = buildingUnlocks(nodes, key);
    const gains = researchGains[key];
    return levels.map(row => {
      const n = numeric(row.level);
      const benefits = [], changes = [];
      const stat = (title, value) => {
        const amount = value(n);
        benefits.push(t(title) + ' ' + formatNumber(amount));
        const increase = n > 0 ? amount - value(n - 1) : 0;
        changes.push(increase ? '+' + formatNumber(increase) : '');
      };
      if (gains) benefits.push(t(gains[1]) + ' +' + formatNumber(n * gains[0]) + '%');
      if (key === 'computer_technology') stat('gameplay.benefit.fleets', level => level + 1);
      if (key === 'intergalactic_research_network') stat('gameplay.benefit.labs', level => level + 1);
      if (key === 'energy_technology') stat('gameplay.benefit.fusion', level => Math.floor(150 * Math.pow(1.05 + .01 * level, 5)));
      if (key === 'astrophysics') {
        stat('gameplay.benefit.planets', level => 1 + Math.ceil(level / 2));
        stat('gameplay.benefit.expeditions', level => Math.floor(Math.sqrt(level)));
      }
      if (key === 'espionage_technology') {
        const visible = reportSections.filter(([, lead]) => n >= lead).map(([name]) => t(name));
        benefits.push([t('shell.resources'), ...visible].join(', '));
      }
      const unlocks = direct.filter(({ need }) => numeric(need.level) === n).map(({ node }) => nodeName(node));
      if (unlocks.length) benefits.push(t('gameplay.research.unlocks') + ' · ' + unlocks.join(', '));
      if (!benefits.length) {
        const next = direct.find(({ need }) => numeric(need.level) > n);
        benefits.push(next ? t('gameplay.research.next_unlock', { level: next.need.level, name: nodeName(next.node) }) : t('gameplay.research.no_unlock'));
      }
      return { ...row, benefits, changes };
    });
  }

  // Amounts explain one research level. Direct unlocks always come from the
  // selected universe's tree, including technologies with no numeric bonus.
  function researchBenefits(key, level, nodes) {
    const badges = [];
    const unlocks = [];
    const percent = new Intl.NumberFormat(language, { style: 'percent' });
    const name = techName(key);
    const at = (value) => t('gameplay.level', { level: value });
    const add = (symbol, label, rows, note = '', unlock = false) => {
      const card = tipCard({ icon: symbol, title: name, text: described(`gameplay.tech_about.${ruleKey(key)}`), rows, note });
      (unlock ? unlocks : badges).push(`<button type="button" class="tip-word research-benefit${unlock ? ' is-unlock' : ''}"${card}>${icon(symbol)}<span>${escapeHtml(label)}</span></button>`);
    };
    const compare = (value) => [[at(level), value(level)], [at(level + 1), value(level + 1), 'good']];
    const gain = researchGains[key];
    if (gain) {
      const [step, label] = gain;
      const bonus = n => '+' + percent.format(n * step / 100);
      add('t-' + key, t(label) + ' ' + bonus(1), compare(bonus), t('gameplay.benefit.base'));
    } else if (key === 'energy_technology') {
      // Fusion output at a fixed reactor level isolates the energy tech bonus.
      const power = n => formatNumber(Math.floor(30 * 5 * Math.pow(1.05 + .01 * n, 5)));
      add('energy', t('gameplay.benefit.fusion'), compare(power), t('gameplay.benefit.reactor'));
    } else if (key === 'computer_technology') {
      add('fleet', t('gameplay.benefit.fleets') + ' +1', compare(n => formatNumber(1 + n)), t('gameplay.benefit.slots'));
    } else if (key === 'intergalactic_research_network') {
      add('research', t('gameplay.benefit.labs') + ' +1', compare(n => formatNumber(n + 1)), t('gameplay.benefit.network'));
    } else if (key === 'astrophysics') {
      const capacity = (symbol, label, count, next) => {
        const amount = formatNumber(count(level));
        add(symbol, label + ' ' + amount + ' → ' + formatNumber(count(next)), [[at(level), amount], [at(next), formatNumber(count(next)), 'good']], label);
      };
      capacity('u-colony_ship', t('gameplay.benefit.planets'), n => 1 + Math.ceil(n / 2), level + 1 + level % 2);
      capacity('fleet', t('gameplay.benefit.expeditions'), n => Math.floor(Math.sqrt(n)), (Math.floor(Math.sqrt(level)) + 1) ** 2);
    } else if (key === 'espionage_technology') {
      add('u-espionage_probe', t('gameplay.benefit.intel'),
        reportSections.map(([label, lead]) => [t(label), '+' + lead]),
        t('gameplay.benefit.probe'));
    }
    const { direct } = buildingUnlocks(nodes, key);
    if (direct.length) {
      const next = direct.find(({ need }) => numeric(need.level) > level);
      const shown = next || direct.at(-1);
      const label = `${at(numeric(shown.need.level))} · ${nodeName(shown.node)}` +
        (direct.length > 1 ? '  +' + formatNumber(direct.length - 1) : '');
      const rows = direct.map(({ node, need }) => [nodeName(node), at(numeric(need.level)), need.met ? 'good' : '']);
      add('tech-tree', label, rows, t('gameplay.benefit.unlock'), true);
    }
    if (!badges.length && !unlocks.length) add('research', name, []);
    const row = (caption, items) => items.length ? `<div class="benefit-row"><span class="order-caption">${escapeHtml(caption)}</span>${items.join('')}</div>` : '';
    return `<div class="effects research-benefits">${row(t('gameplay.effects'), badges)}${row(t('gameplay.research.unlocks'), unlocks)}</div>`;
  }

  async function loadResearch(root) {
    const reload = () => loadResearch(root);
    const current = beginOrders(root);
    try {
      const { planet, planets } = await chosenPlanet(root);
      const [levels, queue, tree, costs, timing] = await Promise.all([
        api('/api/research'), api('/api/research/queue'), api('/api/research/tech-tree'), api('/api/research/costs'), captureApi('/api/themes/current')
      ]);
      const nodes = new Map(tree.nodes.map((node) => [ruleKey(node.id), node]));
      const running = queue.find(isRunning);
      const labId = costs.find(cost => cost.planetId)?.planetId;
      const labOrders = labId && !queue.length ? await api(`/api/planets/${id(labId)}/build-queue`) : [];
      if (!current()) return;
      setOrderTiming(timing);
      const demolishing = labOrders.some(order => order.isDemolition);
      const upgrading = labOrders.some(order => ruleKey(order.buildingType ?? order.itemType) === 'research_lab');
      const pending = queue.length ? queue : upgrading ? labOrders : [];
      const until = demolishing || pending.some(row => row.status === 'paused') ? null : unitQueueUntil(pending);
      const blocked = queue.length ? t('tooltips.research_busy') : demolishing ? t('gameplay.buildings.demolition_busy') : upgrading ? t('refusals.laboratory_upgrading') : '';
      pageHead.fill({
        place: planets.find(item => String(item.id) === String(running?.planetId ?? labId)) || planet,
        running: running && { order: running, symbol: 'research', text: t('gameplay.to_level', { name: techName(running.techId), level: numeric(running.levelTarget) }), endsIn: running.finishesInSeconds },
        facts: [
          levelFact(nodes, 'research_lab'),
          !running && ['research', t('gameplay.research.queue'), t(queue.length ? 'gameplay.paused' : upgrading || demolishing ? 'gameplay.buildings.building' : 'gameplay.idle')],
          ['tech-tree', t('gameplay.research.list'), t('gameplay.of', { amount: levels.filter((tech) => numeric(tech.level) > 0).length, total: levels.length })]
        ].filter(Boolean)
      });
      const isOpen = (tech) => (nodes.get(ruleKey(tech.techId))?.requirements || []).every((item) => item.met);
      const quotes = new Map(costs.map((cost) => [ruleKey(cost.techId), cost]));
      const wanted = query().get('for');
      if (!root._orderSite) researchTab = query().get('tab') === 'tree' ? 'tree' : 'list';
      if (!root._orderSite && wanted && nodes.has(ruleKey(wanted))) { treeChoice = ruleKey(wanted); researchTab = 'tree'; }
      const grouped = TECH_GROUPS.flatMap(([, keys]) => keys || []);
      const card = (tech) => {
        const key = ruleKey(tech.techId);
        const quote = quotes.get(key);
        const node = nodes.get(key);
        const level = numeric(tech.level);
        const { levels: table, badge, tree: treeButton } = catalogueInfo(researchLevelRows(quote?.levels, key, nodes), node, techName(key), level);
        const info = researchBenefits(key, level, nodes) + table;
        if (!isOpen(tech)) return orderCard({
          symbol: `t-${key}`, title: techName(key), about: aboutTech(key), key, level, locked: true,
          badge, tree: treeButton, body: requirementList(node.requirements, {
            onlyMissing: true,
            storage: storageNeed(quote?.levels?.find(row => numeric(row.level) === level + 1)?.cost,
              stockOf(planets.find(item => String(item.id) === String(labId)) || planet))
          }) + info
        });
        if (quote.code) return orderCard({ symbol: `t-${key}`, title: techName(key), about: aboutTech(key), key, level, locked: true, badge, tree: treeButton, body: info + `<p class="order-reason">${icon('info')}${escapeHtml(requestError(400, quote.code, quote.error, 0, quote).message)}</p>` });
        const payer = planets.find((item) => String(item.id) === String(quote.planetId)) || planet;
        const cost = priceOf(quote);
        return orderCard({
          symbol: `t-${key}`, title: techName(key), about: aboutTech(key), key, level, badge, tree: treeButton, cost, targetLevel: quote.nextLevel, stock: stockOf(payer), seconds: quote.timeSeconds, until,
          body: info + (payer.id === planet.id ? '' : `<p class="order-reason">${icon('info')}<span dir="auto">${escapeHtml(t('gameplay.research.paid_by', { name: payer.name }))}</span></p>`),
          action: `<button type="button" data-research="${escapeHtml(tech.techId)}"${blocked ? ' data-queue-busy data-order-label="' + escapeHtml(queue.length ? t('forecast.lab_busy') : blocked) + '"' + refusal(blocked) : ''} aria-label="${escapeHtml(t('gameplay.research_named', { name: techName(key), level: numeric(quote.nextLevel) }))}">${escapeHtml(t('gameplay.research_level', { level: numeric(quote.nextLevel) }))}</button>`
        });
      };
      const tab = (name, label) => `<button type="button" class="tab" role="tab" id="tab-${name}" aria-controls="panel-${name}" aria-selected="${researchTab === name}" data-tab="${name}">${escapeHtml(label)}</button>`;
      orderBoard(root, planet.id, `
        ${queuePanel({
          title: t('gameplay.research.queue'), empty: t('gameplay.research.queue_empty'),
          items: queue.map((order) => ({
            order, title: t('gameplay.to_level', { name: techName(order.techId), level: numeric(order.levelTarget) }),
            detail: order.status === 'paused' ? t('gameplay.paused') : t('gameplay.research.at', { name: planets.find((item) => String(item.id) === String(order.planetId))?.name ?? '' }),
            remaining: isRunning(order) ? order.finishesInSeconds : null, total: order.finishesInSeconds,
            action: cancelButton(order.queueId, techName(order.techId))
          }))
        })}
        <div class="tabs" role="tablist" aria-label="${escapeHtml(t('page.research'))}">${tab('list', t('gameplay.research.list'))}${tab('tree', t('gameplay.research.tree'))}</div>
        <div id="panel-list" role="tabpanel" aria-labelledby="tab-list"${researchTab === 'list' ? '' : ' hidden'}>${TECH_GROUPS.map(([title, keys]) => `<section class="order-section"><h2>${escapeHtml(title())}</h2><ul class="order-grid">${levels.filter((tech) => (keys ? keys.includes(ruleKey(tech.techId)) : !grouped.includes(ruleKey(tech.techId)))).map(card).join('')}</ul></section>`).join('')}</div>
        <div id="panel-tree" role="tabpanel" aria-labelledby="tab-tree"${researchTab === 'tree' ? '' : ' hidden'}></div>`);
      wireCatalogueTrees(root, nodes);
      drawTree($('#panel-tree', root), nodes);
      wireTabs($('.tabs', root), (chosen) => {
        researchTab = chosen.dataset.tab;
        playerPaths.select('tab', researchTab, ['for']);
      });
      wireOrder(root, '[data-research]', async (button) => {
        const answer = await sendOnce('/api/research/start', { technologyType: button.dataset.research }, button.getAttribute('aria-label'));
        return t('gameplay.research.started', { name: techName(answer.technologyType), level: numeric(answer.levelTarget), time: formatDuration(answer.finishesInSeconds) });
      }, reload);
      wireCancel(root, (order) => `/api/research/queue/${id(order)}/cancel`, reload);
      drawForecasts(root);
      startCountdowns(root, soon(reloadView));
      finishOrders(root);
    } catch (error) { if (current()) failure(root, error, reload); }
  }

  const NODE_KINDS = [
    ['technology', 't', () => t('page.research'), techName],
    ['building', 'b', () => t('page.buildings'), buildingName],
    ['unit', 'u', () => t('gameplay.research.units'), unitName]
  ];
  const nodeKind = (node) => NODE_KINDS.find(([kind]) => kind === node.kind) || NODE_KINDS[2];
  const nodeName = (node) => nodeKind(node)[3](node.id);

  /** Everything on one side; on the other, all that the chosen thing needs, down to the first step. */
  function drawTree(panel, nodes) {
    const all = [...nodes.values()];
    if (!nodes.has(treeChoice)) treeChoice = ruleKey((all.find((node) => node.kind === 'unit' && node.requirements.some((item) => !item.met)) || all[0]).id);
    const isOpen = (node) => node.requirements.every((item) => item.met);
    const branch = (node, path) => {
      if (!node.requirements.length) return '';
      return `<ul>${node.requirements.map((item) => {
        const key = ruleKey(item.id);
        const next = nodes.get(key);
        // A thing already on the way down is not opened again.
        const below = next && !path.includes(key) ? branch(next, [...path, key]) : '';
        const symbol = next ? `${nodeKind(next)[1]}-${key}` : 'info';
        return `<li><span class="tree-node${item.met ? ' is-met' : ''}">${icon(symbol)}<span>${escapeHtml(requirementName(item))}</span><span class="tree-level">${escapeHtml(t('gameplay.of', { amount: numeric(item.currentLevel), total: numeric(item.level) }))}</span>${icon(item.met ? 'check' : 'lock')}<span class="sr-only">${escapeHtml(item.met ? t('gameplay.research.met') : t('gameplay.research.unmet'))}</span></span>${below}</li>`;
      }).join('')}</ul>`;
    };
    const chosen = nodes.get(treeChoice);
    panel.innerHTML = `<div class="tree-layout"><div class="tree-list">${NODE_KINDS.map(([kind, prefix, title]) => `<section><h3>${escapeHtml(title())}</h3><ul>${all.filter((node) => node.kind === kind).map((node) => `<li><button type="button" class="tree-choice" data-node="${escapeHtml(ruleKey(node.id))}"${ruleKey(node.id) === treeChoice ? ' aria-current="true"' : ''}>${icon(`${prefix}-${ruleKey(node.id)}`)}<span>${escapeHtml(nodeName(node))}</span>${isOpen(node) ? '' : `${icon('lock')}<span class="sr-only">${escapeHtml(t('gameplay.locked'))}</span>`}</button></li>`).join('')}</ul></section>`).join('')}</div>
      <section class="panel tree-panel" aria-live="polite"><div class="panel-heading"><h2>${escapeHtml(nodeName(chosen))}</h2><span class="status-chip ${isOpen(chosen) ? 'good' : 'locked'}">${escapeHtml(isOpen(chosen) ? t('gameplay.research.unlocked') : t('gameplay.locked'))}</span></div>${chosen.requirements.length ? `<div class="tech-tree">${branch(chosen, [treeChoice])}</div>` : emptyState(t('gameplay.research.no_needs'))}</section></div>`;
    $$('[data-node]', panel).forEach((button) => button.addEventListener('click', () => {
      treeChoice = button.dataset.node;
      playerPaths.select('for', treeChoice, ['tab']);
      const top = $('.tree-list', panel).scrollTop;
      drawTree(panel, nodes);
      $('.tree-list', panel).scrollTop = top;
      $(`[data-node="${treeChoice}"]`, panel).focus({ preventScroll: true });
    }));
  }
