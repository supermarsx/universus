// --- Compare travel at three speeds, without constructing a launch command. ---
  function flightPlanner(root, planet, planets, trade = null) {
    const speeds = [50,80,100];
    const missions = ['transport','deploy','attack','espionage','harvest','colonize','destroy'];
    const cargoKeys = ['metal','crystal','deuterium'];
    const text = key => escapeHtml(t(key));
    const option = (value,label,selected=false) => `<option value="${escapeHtml(String(value))}"${selected ? ' selected' : ''}>${escapeHtml(label)}</option>`;
    const planetOption = p => option(p.id,p.name+' '+place(p),p===planet);
    const coordinate = (name,value) => `<label>${text('gameplay.galaxy.'+name)}
      <input type="number" inputmode="numeric" name="${name}" min="1" step="1" required value="${numeric(value)||''}"></label>`;
    root.innerHTML = `<form method="post" class="panel" id="compare-flight" novalidate>
      <h2>${simulatorImage('large_cargo')}${text('gameplay.fleet.summary')}</h2>
      <p class="field-hint">${text('gameplay.simulator.flight_about')}</p>
      <div class="flight-route">
        <label>${text('gameplay.fleet.from')}<select name="origin">${planets.map(planetOption).join('')}</select></label>
        <label>${text('gameplay.fleet.mission')}<select name="mission">${missions.map(mission=>option(mission,missionName(mission))).join('')}</select></label>
        <label>${text('gameplay.fleet.target')}<select name="kind"></select></label>
      </div>
      <div class="exp-route"><label>${text('gameplay.fleet.own_target')}<select name="own"></select></label>
        ${coordinate('galaxy',planet.galaxy)}${coordinate('system',planet.system)}${coordinate('position',null)}
      </div>
      <section class="sim-group"><div class="sim-tools"><h3>${text('gameplay.fleet.ships_label')}</h3>
        <button type="button" class="secondary compact-button" data-compare-all>${text('gameplay.fleet.all')}</button>
        <button type="button" class="link-button" data-compare-none>${text('gameplay.fleet.clear')}</button>
      </div><ul data-compare-ships></ul></section>
      <div class="cargo-row">${cargoKeys.map(key=>`<div class="field resource-${key}">
        <label for="compare-${key}">${icon(key)}${escapeHtml(RESOURCE_LABELS[key]())}</label>
        <input type="number" min="0" step="1" inputmode="numeric" placeholder="0" name="${key}" id="compare-${key}"></div>`).join('')}</div>
      <p class="form-feedback" role="status"></p><button type="submit">${icon('clock')}${text('gameplay.simulator.compare')}</button>
    </form><div data-compare-results></div>`;

    const form = $('#compare-flight',root);
    const fields = form.elements;
    const target = $('[data-compare-results]',root);
    const origin = () => planets.find(p=>String(p.id)===fields.origin.value);
    const units = () => $$('[data-compare-unit]',form);
    let revision = 0;
    let available;
    function invalidate() {
      revision++;
      feedback(form,'');
      target.replaceChildren();
    }
    function drawShips() {
      const current = origin();
      available = Object.fromEntries(presentUnits(current.ships).filter(([key])=>FLYING.includes(key)));
      const keys = FLYING.filter(key=>available[key] && (!trade || ['small_cargo','large_cargo'].includes(key)));
      $('[data-compare-ships]',form).innerHTML = keys.length ? keys.map(key=>`<li>${simulatorImage(key)}
          <label for="compare-${key}">${escapeHtml(unitName(key))}<small>${escapeHtml(t('gameplay.fleet.available',{amount:available[key]}))}</small></label>
          <input type="number" min="0" max="${available[key]}" step="1" inputmode="numeric" placeholder="0" id="compare-${key}" data-compare-unit="${key}"></li>`).join('')
        : `<li class="idle">${text('gameplay.fleet.none_here')}</li>`;
      for (const button of $$('button',form)) button.disabled = !keys.length;
      for (const key of cargoKeys) fields[key].value = '';
      fields.own.innerHTML = option('',t('gameplay.fleet.choose')) + planets.filter(p=>p!==current).map(p=>option(p.id,p.name+' '+place(p))).join('');
      fields.galaxy.value = current.galaxy;
      fields.system.value = current.system;
      fields.position.value = '';
      if (trade) {
        for (const key of ['galaxy','system','position']) {
          fields[key].value = trade.place[key];
          fields[key].readOnly = true;
        }
        for (const key of cargoKeys) fields[key].readOnly = true;
        fields[trade.wanted.resource].value = trade.wanted.amount;
        if (current === planet) for (const input of units()) input.value = trade.ships[input.dataset.compareUnit] || '';
      }
      invalidate();
    }
    function drawKinds() {
      const mission = fields.mission.value;
      const kinds = MISSIONS[mission].kinds;
      fields.kind.innerHTML = kinds.map(kind=>option(kind,placeKind(kind),kind===fields.kind.value)).join('');
      fields.kind.disabled = kinds.length===1;
      fields.own.disabled = Boolean(trade) || !['transport','deploy'].includes(mission) || planets.length<2;
      if (fields.own.disabled) fields.own.value = '';
      invalidate();
    }
    function quantities(all) {
      for (const field of units()) field.value = all ? field.max : '';
      invalidate();
    }
    fields.origin.addEventListener('change',drawShips);
    fields.mission.addEventListener('change',drawKinds);
    fields.own.addEventListener('change',()=>{
      const dest = planets.find(p=>String(p.id)===fields.own.value);
      if (!dest) return;
      for (const key of ['galaxy','system','position']) fields[key].value = dest[key];
      fields.kind.value = 'planet';
    });
    for (const key of ['galaxy','system','position','kind']) fields[key].addEventListener('input',()=>{fields.own.value='';});
    $('[data-compare-all]',form).addEventListener('click',()=>quantities(true));
    $('[data-compare-none]',form).addEventListener('click',()=>quantities(false));
    form.addEventListener('input',invalidate);
    form.addEventListener('change',invalidate);
    if (trade) {
      fields.mission.value = 'transport';
      fields.mission.disabled = true;
    }
    drawShips();
    drawKinds();

    function result(answer, index) {
      const title = `<h3>${escapeHtml(t('gameplay.percent',{percent:speeds[index]}))}</h3>`;
      if (!answer.ok) return `<section class="panel">${title}<p class="order-reason">${escapeHtml(answer.error)}</p></section>`;
      const trip = answer.value;
      const fact = (key,value) => `<div><dt>${text('gameplay.fleet.'+key)}</dt><dd>${escapeHtml(value)}</dd></div>`;
      const timing = at => t('gameplay.fleet.after',{time:formatDuration(at-trip.now)});
      return `<section class="panel">${title}<dl class="facts">
        ${fact('arrives',timing(trip.arrivesAt))}
        ${fact('back_at',trip.returnsAt ? timing(trip.returnsAt) : t('gameplay.fleet.stays'))}
        ${fact('fuel',formatNumber(trip.fuelRequired))}
        ${fact('free_cargo',t('gameplay.of',{amount:trip.freeCargo,total:trip.cargoCapacity}))}
        ${fact('distance',formatNumber(trip.distance))}</dl></section>`;
    }
    const selectedShips = () => Object.fromEntries(units().filter(input=>Number(input.value)>0)
      .map(input=>[input.dataset.compareUnit,Number(input.value)]));
    if (trade) {
      const use = document.createElement('button');
      use.type = 'button';
      use.className = 'secondary';
      use.textContent = t('gameplay.simulator.use_trade');
      use.addEventListener('click', () => {
        if (!form.reportValidity()) return;
        const ships = selectedShips();
        if (!Object.keys(ships).length) return feedback(form, t('social.market.no_ships'), true);
        trade.use(origin(), ships);
      });
      form.append(use);
    }
    form.addEventListener('submit',event=>{
      event.preventDefault();
      if (!form.reportValidity()) return;
      const mission = fields.mission.value;
      const selected = selectedShips();
      const problem = missingShips(mission,selected,available);
      if (problem) return feedback(form,problem,true);
      const request = {
        sourceKind:'planet', originPlanetId:String(origin().id), mission, targetKind:fields.kind.value,
        targetGalaxy:Number(fields.galaxy.value),targetSystem:Number(fields.system.value),targetPosition:Number(fields.position.value),
        ships:Object.entries(selected).map(([key,count])=>({shipType:camel(key),count})),
        cargo:Object.fromEntries(cargoKeys.map(key=>[key,Number(fields[key].value)])), holdSeconds:0
      };
      const current = revision;
      withButtonLock($('[type="submit"]',form),async()=>{
        feedback(form,t('gameplay.loading'));
        const answers = await Promise.all(speeds.map(speedPercent=>captureApi('/api/fleet/preview',{
          method:'POST', body:jsonBody({...request,speedPercent})
        })));
        if (!form.isConnected || current!==revision) return;
        feedback(form,'');
        target.innerHTML = `<h2 tabindex="-1">${text('gameplay.simulator.route')}</h2>
          <div class="flight-comparison">${answers.map(result).join('')}</div>`;
        $('h2',target).focus();
      });
    });
  }
