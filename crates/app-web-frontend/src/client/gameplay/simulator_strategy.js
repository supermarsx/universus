  // Each plan is a new request to the same battle engine. Keep the form and
  // defending side intact, including officers, allied fleets and protection.
  function strategyPlans(battle) {
    const plans = [];
    const signatures = new Set();
    function add(name, attackers) {
      const proposed = { ...battle, attackers };
      if (simulationProblem(proposed)) return;
      const signature = JSON.stringify(attackers);
      if (signatures.has(signature)) return;
      signatures.add(signature);
      plans.push({ name, battle: proposed });
    }
    const resize = transform => battle.attackers.map(fleet => ({
      ...fleet,
      units: Object.fromEntries(Object.entries(fleet.units)
        .map(([ship,count]) => [ship,transform(ship,count)]).filter(([,count]) => count > 0))
    }));
    add(t('gameplay.strategy.current'), battle.attackers);
    add(t('gameplay.strategy.reserve'), resize((_,count) => Math.floor(count * .75)));
    add(t('gameplay.strategy.cargo'), resize((ship,count) => ['small_cargo','large_cargo'].includes(ship) ? 0 : count));
    if (battle.attackers.every(fleet => !sum(fleet.units) || fleet.weapons < 1000)) {
      add(t('gameplay.strategy.weapons'), battle.attackers.map(fleet =>
        sum(fleet.units) ? { ...fleet, weapons: fleet.weapons + 1 } : fleet));
    }
    return plans;
  }

  function strategyCard(plan, result, index) {
    const losses = side => side.reduce((n,fleet) => n + Object.values(fleet.units)
      .reduce((a,unit) => a + numeric(unit.lost), 0), 0);
    const winner = result.winner === 'attacker' ? t('gameplay.simulator.attackers_win')
      : result.winner === 'defender' ? t('gameplay.simulator.defenders_win') : t('gameplay.battle.draw');
    const start = plan.battle.attackers.reduce((n,fleet) => n + sum(fleet.units), 0);
    const facts = [
      [t('gameplay.strategy.sent'), formatNumber(start)],
      [t('gameplay.strategy.attacker_losses'), formatNumber(losses(result.attackers))],
      [t('gameplay.strategy.defender_losses'), formatNumber(losses(result.defenders))],
      [t('gameplay.battle.loot_won'), formatNumber(sum(result.loot))],
      [t('gameplay.battle.debris'), formatNumber(sum(result.debris))],
      [t('gameplay.simulator.moon_chance'), t('gameplay.percent', {percent:numeric(result.moonChancePercent)})]
    ];
    return `<article><h3>${escapeHtml(plan.name)}</h3>
      <p>${simulatorImage(result.winner)}${escapeHtml(winner)}</p>
      <dl>${facts.map(([label,value]) => `<div><dt>${escapeHtml(label)}</dt><dd>${escapeHtml(value)}</dd></div>`).join('')}</dl>
      <button type="button" class="secondary compact-button" data-run-report="${index}" aria-label="${escapeHtml(t('gameplay.details')+' · '+plan.name)}">${escapeHtml(t('gameplay.details'))}</button></article>`;
  }

  function wireStrategy(form, target, validatedBattle) {
    const box = document.createElement('details');
    box.className = 'panel sim-strategy';
    box.innerHTML = `<summary>${escapeHtml(t('gameplay.strategy.title'))}</summary>
      <p>${escapeHtml(t('gameplay.strategy.about'))}</p>
      <div class="sim-choices"></div>
      <button type="button" data-compare>${escapeHtml(t('gameplay.strategy.run'))}</button>
      <p role="status"></p><div class="strategy-grid"></div>`;
    form.after(box);
    const choices = $('.sim-choices',box), status = $('[role="status"]',box);
    const button = $('[data-compare]',box), grid = $('.strategy-grid',box);
    let revision = 0, running = false, reports = [];
    function reset() {
      revision++;
      running = false;
      reports = [];
      grid.replaceChildren();
      status.textContent = '';
      button.textContent = t('gameplay.strategy.run');
      if (!box.open) return;
      const battle = readSimulation(form);
      const plans = strategyPlans(battle);
      choices.textContent = plans.map(row => row.name).join(' · ');
      const problem = simulationProblem(battle);
      if (!problem && plans.length < 2) status.textContent = t('gameplay.strategy.none');
      button.disabled = !problem && plans.length < 2;
    }
    box.addEventListener('toggle', () => { if (!running && !reports.length) reset(); });
    grid.addEventListener('click', event => {
      const selected = event.target.closest('[data-run-report]');
      if (!selected) return;
      const {plan,result} = reports[Number(selected.dataset.runReport)];
      target.innerHTML = `<p class="eyebrow">${escapeHtml(plan.name)}</p>` + simulationResult(result);
      $('h2', target).focus();
    });
    button.addEventListener('click', async () => {
      if (running) return reset();
      const battle = validatedBattle();
      if (!battle) return;
      reset();
      const plans = strategyPlans(battle);
      if (plans.length < 2) return;
      running = true;
      const at = revision;
      const current = () => box.isConnected && at === revision;
      button.textContent = t('shell.cancel');
      target.replaceChildren();
      try {
        for (const [index,plan] of plans.entries()) {
          status.textContent = t('gameplay.strategy.running', {step:index + 1,total:plans.length});
          const result = await send('/api/combat/simulate', plan.battle);
          if (!current()) return;
          reports.push({plan,result});
          grid.insertAdjacentHTML('beforeend',strategyCard(plan,result,index));
        }
        status.textContent = t('gameplay.strategy.complete');
      } catch (error) {
        if (current()) status.textContent = error.message;
      } finally {
        if (current()) {
          running = false;
          button.textContent = t('gameplay.strategy.run');
        }
      }
    });
    return reset;
  }
