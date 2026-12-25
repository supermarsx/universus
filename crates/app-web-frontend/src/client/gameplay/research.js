
  // --- Research -------------------------------------------------------------

  const TECH_GROUPS = [
    [() => t('gameplay.research.basic'), ['energy_technology', 'laser_technology', 'ion_technology', 'hyperspace_technology', 'plasma_technology']],
    [() => t('gameplay.research.drives'), ['combustion_drive', 'impulse_drive', 'hyperspace_drive']],
    [() => t('gameplay.research.combat'), ['weapons_technology', 'shielding_technology', 'armour_technology']],
    [() => t('gameplay.research.advanced'), null]
  ];
  let researchTab = 'list';
  let treeChoice = '';

  async function loadResearch(root) {
    const reload = () => loadResearch(root);
    loading(root, t('gameplay.loading'));
    try {
      const { planet, planets } = await chosenPlanet(root);
      const [levels, queue, tree, costs] = await Promise.all([
        api('/api/research'), api('/api/research/queue'), api(`/api/research/tech-tree?planetId=${id(planet.id)}`), api('/api/research/costs')
      ]);
      const nodes = new Map(tree.nodes.map((node) => [ruleKey(node.id), node]));
      const running = queue.find(isRunning);
      pageHead.fill({
        place: planet,
        running: running && { symbol: 'research', text: t('gameplay.to_level', { name: techName(running.techId), level: numeric(running.levelTarget) }), endsIn: running.finishesInSeconds },
        facts: [
          levelFact(nodes, 'research_lab'),
          ['research', t('page.research'), t('gameplay.of', { amount: levels.filter((tech) => numeric(tech.level) > 0).length, total: levels.length })]
        ].filter(Boolean)
      });
      const isOpen = (tech) => (nodes.get(ruleKey(tech.techId))?.requirements || []).every((item) => item.met);
      const quotes = new Map(costs.map((cost) => [ruleKey(cost.techId), cost]));
      const wanted = query().get('for');
      if (wanted && nodes.has(ruleKey(wanted))) { treeChoice = ruleKey(wanted); researchTab = 'tree'; }
      const grouped = TECH_GROUPS.flatMap(([, keys]) => keys || []);
      const card = (tech) => {
        const key = ruleKey(tech.techId);
        const quote = quotes.get(key);
        const node = nodes.get(key);
        const info = cardTree(nodes, key);
        const level = numeric(tech.level);
        if (!isOpen(tech)) return orderCard({
          symbol: `t-${key}`, title: techName(key), about: aboutTech(key), key, level, locked: true,
          badge: levelChip(level), body: requirementList(node.requirements, { onlyMissing: true }) + info
        });
        if (quote.code) return orderCard({ symbol: `t-${key}`, title: techName(key), about: aboutTech(key), key, level, locked: true, badge: levelChip(level), body: info + `<p class="order-reason">${icon('info')}${escapeHtml(requestError(400, quote.code, quote.error, 0, quote).message)}</p>` });
        const payer = planets.find((item) => String(item.id) === String(quote.planetId)) || planet;
        const cost = priceOf(quote);
        return orderCard({
          symbol: `t-${key}`, title: techName(key), about: aboutTech(key), key, level, badge: levelChip(level), cost, stock: stockOf(payer), seconds: quote.timeSeconds,
          body: info + (payer.id === planet.id ? '' : `<p class="order-reason">${icon('info')}<span dir="auto">${escapeHtml(t('gameplay.research.paid_by', { name: payer.name }))}</span></p>`),
          action: `<button type="button" data-research="${escapeHtml(tech.techId)}"${queue.length ? ' data-queue-busy' + refusal(t('tooltips.research_busy')) : ''} aria-label="${escapeHtml(t('gameplay.research_named', { name: techName(key), level: numeric(quote.nextLevel) }))}">${escapeHtml(t('gameplay.research_level', { level: numeric(quote.nextLevel) }))}</button>`
        });
      };
      const tab = (name, label) => `<button type="button" class="tab" role="tab" id="tab-${name}" aria-controls="panel-${name}" aria-selected="${researchTab === name}" data-tab="${name}">${escapeHtml(label)}</button>`;
      root.innerHTML = `
        ${queuePanel({
          title: t('gameplay.research.queue'), empty: t('gameplay.research.queue_empty'),
          items: queue.map((order) => ({
            title: t('gameplay.to_level', { name: techName(order.techId), level: numeric(order.levelTarget) }),
            detail: order.status === 'paused' ? t('gameplay.paused') : t('gameplay.research.at', { name: planets.find((item) => String(item.id) === String(order.planetId))?.name ?? '' }),
            remaining: isRunning(order) ? order.finishesInSeconds : null, total: order.finishesInSeconds,
            action: cancelButton(order.queueId, techName(order.techId))
          }))
        })}
        <div class="tabs" role="tablist" aria-label="${escapeHtml(t('page.research'))}">${tab('list', t('gameplay.research.list'))}${tab('tree', t('gameplay.research.tree'))}</div>
        <div id="panel-list" role="tabpanel" aria-labelledby="tab-list"${researchTab === 'list' ? '' : ' hidden'}>${TECH_GROUPS.map(([title, keys]) => `<section class="order-section"><h2>${escapeHtml(title())}</h2><ul class="order-grid">${levels.filter((tech) => (keys ? keys.includes(ruleKey(tech.techId)) : !grouped.includes(ruleKey(tech.techId)))).map(card).join('')}</ul></section>`).join('')}</div>
        <div id="panel-tree" role="tabpanel" aria-labelledby="tab-tree"${researchTab === 'tree' ? '' : ' hidden'}></div>`;
      drawTree($('#panel-tree', root), nodes);
      wireTabs($('.tabs', root), (chosen) => { researchTab = chosen.dataset.tab; });
      wireOrder(root, '[data-research]', async (button) => {
        const answer = await sendOnce('/api/research/start', { technologyType: button.dataset.research }, button.getAttribute('aria-label'));
        return t('gameplay.research.started', { name: techName(answer.technologyType), level: numeric(answer.levelTarget), time: formatDuration(answer.finishesInSeconds) });
      }, reload);
      wireCancel(root, (order) => `/api/research/queue/${id(order)}/cancel`, reload);
      drawForecasts(root);
      startCountdowns(root, soon(reloadView));
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

  const NODE_KINDS = [
    ['technology', 't', () => t('page.research'), techName],
    ['building', 'b', () => t('page.buildings'), buildingName],
    ['unit', 'u', () => t('gameplay.research.units'), unitName]
  ];
  const nodeKind = (node) => NODE_KINDS.find(([kind]) => kind === node.kind) || NODE_KINDS[2];
  const nodeName = (node) => nodeKind(node)[3](node.id);

  // Direct requirements and what each level contributes to other branches.
  function cardTree(nodes, key) {
    const node = nodes?.get(key);
    if (!node) return '';
    const needs = node.requirements;
    const uses = [];
    for (const other of nodes.values()) {
      const requirement = other.requirements.find(item => ruleKey(item.id) === key);
      if (requirement) uses.push({ other, level: numeric(requirement.level), met: requirement.met });
    }
    uses.sort((a, b) => a.level - b.level);
    const count = needs.length ? ' · ' + t('gameplay.of', { amount: needs.filter(r => r.met).length, total: needs.length }) : '';
    const rows = uses.map(({ other, level, met }) =>
      `<li class="${met ? 'is-met' : ''}">${icon(met ? 'check' : 'lock')}<span>${escapeHtml(t('gameplay.level', { level }))} · ${escapeHtml(nodeName(other))}</span></li>`).join('');
    return `<details class="card-tree"><summary>${escapeHtml(t('gameplay.research.tree') + count)}</summary>
      ${needs.length ? requirementList(needs) : `<p>${escapeHtml(t('gameplay.research.no_needs'))}</p>`}
      ${rows ? `<strong>${escapeHtml(t('gameplay.research.required_by'))}</strong><ul class="requirements">${rows}</ul>` : ''}
      <a href="/research?for=${encodeURIComponent(key)}">${escapeHtml(t('gameplay.research.tree'))} · ${escapeHtml(nodeName(node))}</a></details>`;
  }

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
      const top = $('.tree-list', panel).scrollTop;
      drawTree(panel, nodes);
      $('.tree-list', panel).scrollTop = top;
      $(`[data-node="${treeChoice}"]`, panel).focus({ preventScroll: true });
    }));
  }
