// --- Expeditions: a hypothetical flight, never an order ----------------------
  function expeditionPlanner(planet, planets, levels) {
    const text = key => escapeHtml(t(key));
    const ships = Object.fromEntries(presentUnits(planet.ships));
    const choices = planets.map(p=>`<option value="${escapeHtml(String(p.id))}"${String(p.id)===String(planet.id) ? ' selected' : ''}>${escapeHtml(p.name)} ${place(p)}</option>`).join('');
    const coord = (name,value) => `<label>${text('gameplay.galaxy.'+name)}<input name="${name}" type="number" min="1" step="1" required inputmode="numeric" value="${numeric(value)}"></label>`;
    return `<form method="post" id="expedition-form" class="panel" novalidate>
      <h2>${simulatorImage('surveyor')}${text('gameplay.simulator.expedition')}</h2>
      <p class="field-hint">${text('gameplay.simulator.exp_about')}</p>
      <div class="exp-route"><label>${text('gameplay.fleet.from')}<select name="origin">${choices}</select></label>
        ${coord('galaxy',planet.galaxy)}${coord('system',planet.system)}
        <label>${text('gameplay.simulator.exp_stay')}<input type="number" name="explore" min="0" max="48" step="1" inputmode="numeric" value="0" required></label>
        <label>${text('gameplay.fleet.speed')}<select name="speed">${Array.from({length:10},(_,i)=>`<option value="${100-i*10}">${escapeHtml(t('gameplay.percent',{percent:100-i*10}))}</option>`).join('')}</select></label>
      </div>
      <div class="sim-tools">
        <button type="button" class="secondary compact-button" data-exp-mine>${text('gameplay.simulator.mine')}</button>
        <button type="button" class="link-button" data-exp-clear>${text('gameplay.simulator.clear')}</button>
        <span class="level-chip" data-exp-count></span>
      </div>
      <section class="sim-group"><h3>${text('gameplay.fleet.ships_label')}</h3>
        <ul>${FLYING.map(key=>`<li>${simulatorImage(key)}<label for="exp-${key}">${escapeHtml(unitName(key))}</label>
          <input type="number" min="0" max="1000000000" step="1" inputmode="numeric" data-exp-ship="${key}" id="exp-${key}" placeholder="0" value="${ships[key] || ''}"></li>`).join('')}</ul>
      </section>
      <p class="form-feedback" role="status"></p><button type="submit">${icon('m-expedition')}${text('gameplay.simulator.exp_plan')}</button>
    </form><div id="expedition-result"></div>`;
  }

  function expeditionResult(trip,request) {
    const text = key => escapeHtml(t(key));
    const fact = (symbol, key, value) => `<div>${icon(symbol)}<dt>${text(key)}</dt><dd>${escapeHtml(value)}</dd></div>`;
    const goods = ['metal', 'crystal', 'deuterium', 'darkMatter'].filter(key => trip.weights[key] != null);
    const labelOf = key => key === 'darkMatter' ? t('shell.resource.dark_matter') : RESOURCE_LABELS[key]();
    const odds = [
      ...goods.map(key => [key, labelOf(key)]),
      ['nothing',t('gameplay.simulator.exp_empty')], ['shipLoss',t('gameplay.simulator.exp_loss')],
      ['ships',t('gameplay.simulator.exp_ships')], ['blackHole',t('gameplay.simulator.exp_hole')],
      ['pirates',t('gameplay.simulator.exp_pirates')], ['aliens',t('gameplay.simulator.exp_aliens')]
    ].filter(([key]) => trip.weights[key] != null);
    const finds = (title, prefix) => `<div><dt>${text(title)}</dt>${goods.map(key => {
      const field = prefix + key[0].toUpperCase() + key.slice(1);
      return `<dd>${icon(key)}<span>${escapeHtml(labelOf(key))}</span><strong>${formatNumber(trip.weights[key] ? trip[field] : 0)}</strong></dd>`;
    }).join('')}</div>`;
    const hours = (trip.returnsAt - trip.now) / 3600;
    const net = numeric(trip.expectedDeuterium) - numeric(trip.fuelRequired);
    const enemies = [['pirates',trip.piratePercent],['aliens',trip.alienPercent]].filter(([key]) => trip.weights[key] > 0);
    return `<section class="panel">
      <h2 tabindex="-1">${text('gameplay.simulator.exp_odds')}</h2>
      <ul class="exp-odds">${odds.map(([key,label])=>`<li><span>${escapeHtml(label)}</span><strong>${escapeHtml(t('gameplay.percent',{percent:numeric(trip.weights[key])}))}</strong>
        <meter aria-hidden="true" min="0" max="100" value="${numeric(trip.weights[key])}"></meter></li>`).join('')}</ul>
      <dl class="exp-finds">${finds('gameplay.simulator.exp_max','max')}${finds('gameplay.simulator.exp_average','expected')}</dl>
      <p class="field-hint">${trip.surveyorBonus ? statusChip(t('gameplay.simulator.exp_bonus'),'good') : ''} ${text('gameplay.unit_about.surveyor')}</p>
      ${trip.classBonus || trip.hourlyBonus ? `<p class="field-hint">${escapeHtml(t('gameplay.simulator.exp_boosts', { bonus: numeric(trip.classBonus), rate: numeric(trip.hourlyBonus), percent: numeric(trip.holdBonus) }))}</p>` : ''}
      ${trip.weights.ships ? `<h3>${text('gameplay.simulator.exp_ships')}</h3><p>${escapeHtml(t('gameplay.simulator.exp_salvage',{max: trip.maxShips, average: formatNumber(trip.expectedShips)}))}</p>
        <ul class="exp-loss">${trip.salvage.map(key=>`<li>${simulatorImage(key)}<span>${escapeHtml(unitName(key))}</span></li>`).join('')}</ul>` : ''}
      ${trip.weights.blackHole ? `<p class="field-hint">${escapeHtml(t('gameplay.simulator.exp_risk', {percent: trip.weights.blackHole}))}</p>` : ''}
      <h3>${text('gameplay.fleet.summary')}</h3>
      <dl class="plan-facts">
        ${fact('m-expedition','gameplay.simulator.exp_slots',t('gameplay.of',{amount:trip.activeExpeditions,total:trip.expeditionSlots}))}
        ${fact('m-expedition','gameplay.fleet.target',place({galaxy:request.targetGalaxy,system:request.targetSystem,position:trip.targetPosition}))}
        ${fact('galaxy','gameplay.fleet.distance',formatNumber(trip.distance))}
        ${fact('clock','gameplay.fleet.arrives',t('gameplay.fleet.after',{time:formatDuration(trip.arrivesAt-trip.now)}))}
        ${fact('m-return','gameplay.fleet.back_at',t('gameplay.fleet.after',{time:formatDuration(trip.returnsAt-trip.now)}))}
        ${fact('deuterium','gameplay.fleet.fuel',formatNumber(trip.fuelRequired))}
        ${trip.expectedDeuterium != null && hours > 0 ? fact('deuterium','gameplay.simulator.exp_net',formatNumber(net / hours)) : ''}
        ${fact('m-transport','gameplay.spec.cargo',formatNumber(trip.cargoCapacity))}
        ${fact('metal','gameplay.simulator.exp_limit',formatNumber(trip.metalLimit))}
        ${trip.crystalLimit != null ? fact('crystal','gameplay.simulator.exp_crystal_cap',formatNumber(trip.crystalLimit)) : ''}
        ${trip.deuteriumLimit != null ? fact('deuterium','gameplay.simulator.exp_deuterium_cap',formatNumber(trip.deuteriumLimit)) : ''}
      </dl>
      ${enemies.length ? `<h3>${text('gameplay.simulator.exp_combat')}</h3>
        ${enemies.map(([key, strength]) => `<p>${escapeHtml(t('gameplay.simulator.exp_' + key + '_fleet',{strength}))}</p>`).join('')}
        <p class="field-hint">${text('gameplay.simulator.exp_difficulty')}</p>` : ''}
      ${trip.weights.shipLoss > 0 ? `<h3>${text('gameplay.simulator.exp_loss')}</h3><p class="field-hint">${text('gameplay.simulator.exp_loss_help')}</p>
      <ul class="exp-loss">${trip.losses.map(row=>`<li>${simulatorImage(row.shipType)}<span>${escapeHtml(unitName(row.shipType))}</span><strong>−${formatNumber(row.lost)}</strong></li>`).join('')}</ul>` : ''}
    </section>`;
  }

  function wireExpedition(root, planet, planets, levels) {
    const form = $('#expedition-form',root);
    const fields = form.elements;
    const target = $('#expedition-result',root);
    const units = $$('[data-exp-ship]',form);
    const origin = () => planets.find(p=>String(p.id)===fields.origin.value) || planet;
    let revision = 0;
    function changed() {
      revision++;
      feedback(form,'');
      target.replaceChildren();
      $('[data-exp-count]',form).textContent = t('gameplay.fleet.ships',{count:units.reduce((s,input)=>s+numeric(input.value),0)});
    }
    function fill(source) {
      const ships = Object.fromEntries(presentUnits(source));
      units.forEach(input=>{input.value=ships[input.dataset.expShip] || '';});
      changed();
    }
    fields.origin.addEventListener('change',()=>{
      fields.galaxy.value = origin().galaxy;
      fields.system.value = origin().system;
      changed();
    });
    $('[data-exp-mine]',form).addEventListener('click',()=>fill(origin().ships));
    $('[data-exp-clear]',form).addEventListener('click',()=>fill({}));
    form.addEventListener('input',changed);
    form.addEventListener('change',changed);
    changed();
    form.addEventListener('submit',event=>{
      event.preventDefault();
      if (!form.reportValidity()) return;
      const ships = units.filter(input=>Number(input.value)>0).map(input=>({shipType:camel(input.dataset.expShip),count:Number(input.value)}));
      if (!ships.length) return feedback(form,t('gameplay.fleet.pick_ships'),true);
      const request = {originPlanetId:String(origin().id),targetGalaxy:Number(fields.galaxy.value),
        targetSystem:Number(fields.system.value),speedPercent:Number(fields.speed.value),ships};
      if (Number(fields.explore.value)) request.holdSeconds = Number(fields.explore.value)*3600;
      const current = revision;
      withButtonLock($('[type="submit"]',form),async()=>{
        feedback(form,t('gameplay.loading'));
        try {
          const result = await send('/api/fleet/expedition-calculator',request);
          if (!form.isConnected || revision !== current) return;
          feedback(form,'');
          target.innerHTML = expeditionResult(result,request);
          $('h2',target).focus();
        } catch(error) {
          if (form.isConnected && revision===current) feedback(form,error.message,true);
        }
      });
    });
  }
