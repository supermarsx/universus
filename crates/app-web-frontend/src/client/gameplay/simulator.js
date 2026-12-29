
  // --- Battle simulator -------------------------------------------------------

  /** As many as the server takes on one side. */
  const SIMULATED_FLEETS = 10;
  const COMBAT_LEVELS = { weapons: 'weapons_technology', shielding: 'shielding_technology', armour: 'armour_technology' };
  const RESOURCE_NAMES = ['metal', 'crystal', 'deuterium'];

  /** The first defender is the target itself, the others are allies who hold there. */
  const isGarrison = (side, index) => side === 'defenders' && index === 0;
  const unitsFor = (side, index) => (isGarrison(side, index) ? [...FLYING, 'solar_satellite', 'excavator', ...DEFENCES] : FLYING);
  const emptyFleet = () => ({ units: {}, weapons: 0, shielding: 0, armour: 0, admiral: false, engineer: false });

  /** A fleet with what the player has at a place, without what cannot be there. */
  function fleetOf(units, levels, side, index) {
    const known = unitsFor(side, index);
    return {
      ...emptyFleet(),
      ...Object.fromEntries(Object.entries(COMBAT_LEVELS).map(([field, tech]) => [field, numeric(levels[tech])])),
      units: Object.fromEntries(presentUnits(units).filter(([key]) => known.includes(key)))
    };
  }

  /** What is still missing before the server can be asked. */
  function simulationProblem(battle) {
    if (!battle.attackers.some((fleet) => sum(fleet.units))) return t('gameplay.simulator.no_attacker');
    if (!battle.defenders.some((fleet) => sum(fleet.units))) return t('gameplay.simulator.no_defender');
    if ([battle.attackers, battle.defenders].some(side => side.reduce((n, fleet) => n + sum(fleet.units), 0) > 1000000)) return t('gameplay.simulator.limit');
    return '';
  }

  const simulatedName = (side, index) => (isGarrison(side, index) ? t('gameplay.simulator.garrison') : t(side === 'attackers' ? 'gameplay.simulator.attacker' : 'gameplay.simulator.holder', { number: side === 'attackers' ? index + 1 : index }));

  function simulatedFleet(fleet, side, index, count) {
    const key = `${side}-${index}`;
    const name = simulatedName(side, index);
    const field = (kind, name, label, value, max) => `<label for="${key}-${name}">${escapeHtml(label)}</label><input id="${key}-${name}" type="number" inputmode="numeric" min="0" max="${max}" step="1" placeholder="0" value="${value || ''}" data-${kind}="${name}">`;
    const check = (officer, label) => `<label class="sim-officer">${simulatorImage(officer)}<input type="checkbox" data-officer="${officer}"${fleet[officer] ? ' checked' : ''}>${escapeHtml(label)}</label>`;
    const group = (title, units) => `<section class="sim-group"><h4>${escapeHtml(title)}</h4><ul>${units.map(unit => `<li>${simulatorImage(unit)}${field('unit', unit, unitName(unit), numeric(fleet.units[unit]), 1000000)}</li>`).join('')}</ul></section>`;
    return `<fieldset class="sim-fleet" data-side="${side}" data-index="${index}"><legend class="sr-only">${escapeHtml(name)}</legend>
      <div class="panel-heading"><h4>${escapeHtml(name)}</h4><span class="level-chip" data-total>${escapeHtml(t('gameplay.simulator.total'))} · ${formatNumber(sum(fleet.units))}</span>
      ${count > 1 && !isGarrison(side, index) ? `<button type="button" class="link-button" data-remove aria-label="${escapeHtml(t('gameplay.simulator.remove_named', { name }))}">${escapeHtml(t('gameplay.simulator.remove'))}</button>` : ''}</div>
      <div class="sim-tools"><button type="button" class="secondary compact-button" data-mine aria-label="${escapeHtml(t('gameplay.simulator.mine_named', { name }))}">${escapeHtml(t('gameplay.simulator.mine'))}</button>
        <button type="button" class="secondary compact-button" data-source="own" aria-expanded="false" aria-controls="${key}-pick">${escapeHtml(t('gameplay.simulator.own'))}</button>
        <button type="button" class="secondary compact-button" data-source="spy" aria-expanded="false" aria-controls="${key}-pick">${escapeHtml(t('gameplay.simulator.spy'))}</button>
        <button type="button" class="link-button" data-clear>${escapeHtml(t('gameplay.simulator.clear'))}</button>
      </div>
      <div id="${key}-pick" class="sim-pick" hidden></div>
      <p class="sim-origin" role="status"></p>
      <label class="sim-toggle"><input type="checkbox" data-filter>${escapeHtml(t('gameplay.simulator.selected'))}</label>
      ${group(t('gameplay.shipyard.ships'), unitsFor(side, index).filter(unit => !DEFENCES.includes(unit)))}
      ${isGarrison(side, index) ? group(t('gameplay.shipyard.defences'), DEFENCES) : ''}
      <div class="sim-research">${Object.entries(COMBAT_LEVELS).map(([level, tech]) => `<div>${simulatorImage(tech)}${field('level', level, techName(tech), numeric(fleet[level]), 1000)}</div>`).join('')}</div>
      <div class="sim-tools">${check('admiral', t('gameplay.simulator.admiral'))}${isGarrison(side, index) ? check('engineer', t('gameplay.simulator.engineer')) : ''}</div>
    </fieldset>`;
  }

  // Group by ship type before rounding. Defences never travel with a fleet.
  function simulationSelection(sources, percent, side, index) {
    const unique = [...new Map(sources.map(source => [source.id, source])).values()];
    const mobileOnly = unique.filter(source => source.kind === 'planet' || source.kind === 'moon').length > 1;
    const units = {};
    for (const source of unique) {
      for (const [unit, count] of presentUnits(source.units)) {
        if (mobileOnly && !FLYING.includes(unit)) continue;
        units[unit] = (units[unit] || 0) + count;
      }
    }
    const ratio = Math.min(100, Math.max(0, numeric(percent)));
    for (const unit of Object.keys(units)) units[unit] = Math.floor(units[unit] * ratio / 100);
    return fleetOf(units, unique[0]?.levels ?? {}, side, index);
  }

  /** What stands in the form, as the server wants it. */
  function readSimulation(form) {
    const whole = (input) => Math.max(0, Math.floor(numeric(input.value)));
    const side = (name) => $$(`[data-side="${name}"]`, form).map((part) => ({
      ...emptyFleet(),
      units: Object.fromEntries($$('[data-unit]', part).map((input) => [input.dataset.unit, whole(input)]).filter(([, count]) => count > 0)),
      ...Object.fromEntries($$('[data-level]', part).map((input) => [input.dataset.level, whole(input)])),
      ...Object.fromEntries($$('[data-officer]', part).map((input) => [input.dataset.officer, input.checked]))
    }));
    return {
      attackers: side('attackers'), defenders: side('defenders'),
      stock: Object.fromEntries(RESOURCE_NAMES.map((name) => [name, whole(form.elements[name])])),
      protection: form.elements.protection.checked
    };
  }

  function simulationResult(result) {
    const facts = [
      [t('gameplay.battle.loot_won'), sum(result.loot) ? costList(result.loot) : escapeHtml(t('gameplay.simulator.nothing'))],
      [t('gameplay.battle.debris'), sum(result.debris) ? costList(result.debris) : escapeHtml(t('gameplay.simulator.nothing'))],
      [t('gameplay.simulator.moon_chance'), escapeHtml(t('gameplay.percent', { percent: numeric(result.moonChancePercent) }))]
    ];
    const table = (fleet, side, index) => {
      const name = simulatedName(side, index);
      const rows = Object.entries(fleet.units);
      return `<section class="panel"><h3>${escapeHtml(name)}</h3>${dataTable({
        caption: t('gameplay.battle.forces_caption'), rows, empty: t('gameplay.battle.no_forces'), columns: [
          { label: t('gameplay.battle.unit'), html: ([key]) => `<span class="unit-name">${simulatorImage(key)}${escapeHtml(unitName(key))}</span>` },
          { label: t('gameplay.battle.before'), number: true, value: ([, unit]) => formatNumber(unit.start) },
          { label: t('gameplay.battle.lost_units'), number: true, value: ([, unit]) => formatNumber(unit.lost) },
          ...(rows.some(([, unit]) => unit.rebuilt) ? [{ label: t('gameplay.battle.rebuilt'), number: true, value: ([, unit]) => formatNumber(unit.rebuilt) }] : []),
          { label: t('gameplay.simulator.left'), number: true, value: ([, unit]) => formatNumber(unit.survived + unit.rebuilt) }
        ]
      })}${sum(fleet.loot) ? costList(fleet.loot) : ''}</section>`;
    };
    const end = { attacker: () => t('gameplay.simulator.attackers_win'), defender: () => t('gameplay.simulator.defenders_win'), draw: () => t('gameplay.battle.draw') }[result.winner]();
    return `<section class="battle-head"><h2 tabindex="-1">${simulatorImage(result.winner)}${escapeHtml(end)}</h2><p>${escapeHtml(t('gameplay.simulator.rounds', { count: numeric(result.rounds) }))}</p></section>
      <dl class="battle-facts">${facts.map(([label, value], i) => `<div class="panel"><dt>${simulatorImage(['loot','debris','moon'][i])}${escapeHtml(label)}</dt><dd>${value}</dd></div>`).join('')}</dl>
      <div class="columns">${['attackers', 'defenders'].flatMap((side) => result[side].map((fleet, index) => table(fleet, side, index))).join('')}</div>`;
  }

  function wireSimulationSources(form, fleets, planets, planet, levels, changed) {
    let edited = false;
    form.addEventListener('input', () => { edited = true; });
    const wanted = query().get('spy');
    const choices = new WeakMap();
    const total = part => $$('[data-unit]', part).reduce((n, input) => n + Math.max(0, Math.floor(numeric(input.value))), 0);
    const refresh = part => {
      const count = total(part);
      $('[data-total]', part).textContent = t('gameplay.simulator.total') + ' · ' + formatNumber(count);
      const toggle = $('[data-filter]', part);
      toggle.disabled = !count && !toggle.checked;
      for (const group of $$('.sim-group', part)) {
        for (const input of $$('[data-unit]', group)) input.closest('li').hidden = toggle.checked && !numeric(input.value) && input !== document.activeElement;
        group.hidden = !group.querySelector('li:not([hidden])');
      }
    };
    function close(part) {
      const box = $('.sim-pick', part);
      box.hidden = true;
      box.replaceChildren();
      choices.delete(part);
      for (const button of $$('[data-source]', part)) button.setAttribute('aria-expanded', 'false');
    }
    function apply(part, sources, percent) {
      const { side, index } = part.dataset;
      const fleet = simulationSelection(sources, percent, side, Number(index));
      for (const input of $$('[data-unit]', part)) input.value = fleet.units[input.dataset.unit] || '';
      for (const input of $$('[data-level]', part)) input.value = fleet[input.dataset.level] || '';
      for (const input of $$('[data-officer]', part)) input.checked = false;
      if (isGarrison(side, Number(index))) {
        for (const key of RESOURCE_NAMES) form.elements[key].value = sources[0]?.stock?.[key] ?? '';
        form.elements.protection.checked = false;
      }
      const note = sources.map(source => source.label).join(' + ');
      const missing = sources[0]?.missing;
      $('.sim-origin', part).textContent = (note ? note + ' · ' + t('gameplay.percent', { percent }) : '')
        + (missing?.length ? ' · ' + t('gameplay.simulator.unknown') + ' — ' + missing.join(', ') : '');
      $('[data-filter]', part).checked = false;
      close(part);
      refresh(part);
      changed();
    }
    function selected(part) {
      const { sources, report } = choices.get(part);
      const indexes = report ? [$('[data-report]', part).value] : $$('[data-pick]:checked', part).map(input => input.value);
      return indexes.map(i => sources[i]).filter(Boolean);
    }
    function preview(part) {
      const picked = selected(part);
      const portion = $('[data-share]', part);
      const { side, index } = part.dataset;
      const count = sum(simulationSelection(picked, portion.value, side, Number(index)).units);
      $('[data-preview]', part).textContent = t('gameplay.simulator.total') + ' · ' + formatNumber(count);
      $('[data-apply]', part).disabled = !picked.length || !portion.checkValidity() || !portion.value;
    }
    async function open(part, button, direct = false) {
      const report = button.dataset.source === 'spy';
      const wasOpen = button.getAttribute('aria-expanded') === 'true';
      close(part);
      if (wasOpen) return;
      const box = $('.sim-pick', part);
      button.setAttribute('aria-expanded', 'true');
      box.hidden = false;
      box.textContent = t('gameplay.loading');
      const request = {};
      choices.set(part, request);
      try {
        const sources = report ? await simulatorSpySources(wanted) : await simulatorOwnSources(planets, levels, planet.id);
        if (!part.isConnected || choices.get(part) !== request) return;
        const match = report && sources.find(source => source.id === wanted);
        if (direct && match && !edited) {
          apply(part, [match], 100);
          return;
        }
        if (!sources.length) {
          box.textContent = t('gameplay.simulator.none');
          return;
        }
        choices.set(part, { sources, report });
        const options = report
          ? `<label class="field">${escapeHtml(t('gameplay.simulator.spy'))}<select data-report>${sources.map((source, i) => `<option value="${i}"${source === match ? ' selected' : ''}>${escapeHtml(source.label)}</option>`).join('')}</select></label>`
          : `<button type="button" class="link-button" data-select-all>${escapeHtml(t('gameplay.simulator.all'))}</button>
            <div class="sim-sources">${sources.map((source, i) => `<label><input type="checkbox" data-pick value="${i}"${source.current ? ' checked' : ''}><span>${escapeHtml(source.label)}</span><strong>${formatNumber(sum(fleetOf(source.units, {}, part.dataset.side, Number(part.dataset.index)).units))}</strong></label>`).join('')}</div>`;
        box.innerHTML = `${sources.unavailable?.length ? `<p role="status">${escapeHtml(t('gameplay.simulator.partial'))}</p>` : ''}
          ${direct && !match ? `<p role="alert">${escapeHtml(t('gameplay.simulator.report_missing'))}</p>` : ''}
          <p>${escapeHtml(t(report ? 'gameplay.simulator.manual' : 'gameplay.simulator.combine'))}</p>${options}
          <div class="sim-tools"><label>${escapeHtml(t('gameplay.simulator.share'))} <input data-share type="number" min="1" max="100" step="1" value="100" inputmode="numeric"> %</label>
          ${[25, 50, 75, 100].map(n => `<button type="button" class="secondary compact-button" data-portion="${n}">${escapeHtml(t('gameplay.percent', { percent: n }))}</button>`).join('')}</div>
          <div class="sim-tools"><span data-preview aria-live="polite"></span><button type="button" class="compact-button" data-apply>${escapeHtml(t('gameplay.simulator.apply'))}</button><button type="button" class="link-button" data-cancel>${escapeHtml(t('gameplay.cancel'))}</button></div>`;
        preview(part);
      } catch (error) {
        if (choices.get(part) === request) box.textContent = error.message;
      }
    }
    fleets.addEventListener('input', event => {
      const part = event.target.closest('[data-side]');
      if (!part) return;
      if (event.target.closest('.sim-pick')) preview(part);
      else refresh(part);
    });
    fleets.addEventListener('click', event => {
      const button = event.target.closest('button');
      const part = button?.closest('[data-side]');
      if (!part) return;
      if (button.hasAttribute('data-mine')) return apply(part, [{ id: planet.id, label: planet.name, kind: 'planet', units: { ...planet.ships, ...planet.defences }, levels }], 100);
      if (button.dataset.source) return open(part, button);
      if (button.hasAttribute('data-clear')) return apply(part, [], 100);
      if (!button.closest('.sim-pick')) return;
      const previous = $('[aria-expanded="true"]', part);
      if (button.hasAttribute('data-cancel')) close(part);
      else if (button.hasAttribute('data-apply')) apply(part, selected(part), Number($('[data-share]', part).value));
      else {
        if (button.dataset.portion) $('[data-share]', part).value = button.dataset.portion;
        if (button.hasAttribute('data-select-all')) {
          const inputs = $$('[data-pick]', part);
          const all = inputs.every(input => input.checked);
          for (const input of inputs) input.checked = !all;
          button.textContent = t(all ? 'gameplay.simulator.all' : 'gameplay.simulator.clear');
        }
        preview(part);
        return;
      }
      previous?.focus();
    });
    fleets.addEventListener('keydown', event => {
      if (event.key === 'Enter' && event.target.matches('[data-share]')) {
        event.preventDefault();
        $('[data-apply]', event.target.closest('.sim-pick')).click();
      }
    });
    if (wanted) {
      const part = $('[data-side="defenders"][data-index="0"]', fleets);
      open(part, $('[data-source="spy"]', part), true);
    }
    return refresh;
  }

  async function loadSimulator(root, planners) {
    loading(root, t('gameplay.loading'));
    try {
      const [{ planet, planets }, research] = await Promise.all([chosenPlanet(root), api('/api/research')]);
      const levels = Object.fromEntries(research.map((tech) => [ruleKey(tech.techId), tech.level]));
      const mine = (side, index) => fleetOf({ ...planet.defences, ...planet.ships }, levels, side, index);
      root.innerHTML = `<form method="post" id="simulator-form" class="panel" novalidate>
        <h2>${simulatorImage('battleship')}${escapeHtml(t('gameplay.simulator.combat'))}</h2>
        <p class="field-hint">${escapeHtml(t('gameplay.simulator.about'))}</p>
        <div id="simulated-fleets"></div>
        <section class="sim-stock"><h3>${escapeHtml(t('gameplay.simulator.stock'))}</h3><div class="cargo-row">${RESOURCE_NAMES.map((name) => `<div class="field resource-${name}"><label for="stock-${name}">${simulatorImage(name)}${escapeHtml(RESOURCE_LABELS[name]())}</label><input id="stock-${name}" name="${name}" type="number" inputmode="numeric" min="0" step="1" placeholder="0"></div>`).join('')}</div><div class="field field-check"><input id="simulator-protection" type="checkbox" name="protection"><label for="simulator-protection">${simulatorImage('protection')}${escapeHtml(t('gameplay.simulator.protection'))}</label></div></section>
        <p class="form-feedback" role="status"></p><button type="submit">${icon('m-attack')}<span>${escapeHtml(t('gameplay.simulator.fight'))}</span></button></form><div id="simulation-result"></div>`;
      const form = $('#simulator-form', root);
      const fleets = $('#simulated-fleets', root);
      const draw = (battle) => {
        fleets.innerHTML = ['attackers', 'defenders'].map((side) => `<section class="sim-side"><div class="panel-heading"><h3>${simulatorImage(side)}${escapeHtml(t(`gameplay.battle.${side}`))}</h3>${battle[side].length < SIMULATED_FLEETS ? `<button type="button" class="secondary compact-button" data-add="${side}">${escapeHtml(t(side === 'attackers' ? 'gameplay.simulator.add_attacker' : 'gameplay.simulator.add_holder'))}</button>` : ''}</div>${battle[side].map((fleet, index) => simulatedFleet(fleet, side, index, battle[side].length)).join('')}</section>`).join('');
      };
      draw({ attackers: [mine('attackers', 0)], defenders: [emptyFleet()] });
      let revision = 0;
      function validatedBattle() {
        for (const input of $$('input:not([data-share])', form)) if (!input.reportValidity()) return;
        const battle = readSimulation(form);
        const missing = simulationProblem(battle);
        feedback(form, missing, !!missing);
        if (missing) return;
        revision++;
        return battle;
      }
      const clearStrategy = wireStrategy(form, $('#simulation-result', root), validatedBattle);
      const changed = () => {
        revision++;
        clearStrategy();
        $('#simulation-result', root).replaceChildren();
        feedback(form, '');
      };
      form.addEventListener('input', event => {
        if (!event.target.closest('.sim-pick, [data-filter]')) changed();
      });
      const refresh = wireSimulationSources(form, fleets, planets, planet, levels, changed);
      for (const part of $$('[data-side]', fleets)) refresh(part);
      fleets.addEventListener('click', (event) => {
        const button = event.target.closest('button');
        if (!button?.matches('[data-add],[data-remove]')) return;
        const origins = $$('[data-side]', fleets).map(part => ({
          side: part.dataset.side, text: $('.sim-origin', part).textContent, filter: $('[data-filter]', part).checked
        }));
        const battle = readSimulation(form);
        const { side, index } = button.closest('[data-side]')?.dataset ?? { side: button.dataset.add };
        if (button.dataset.add) battle[side].push(emptyFleet());
        else {
          battle[side].splice(Number(index), 1);
          origins.splice(origins.indexOf(origins.filter(item => item.side === side)[index]), 1);
        }
        draw(battle);
        changed();
        for (const part of $$('[data-side]', fleets)) {
          const saved = origins.filter(item => item.side === part.dataset.side)[part.dataset.index];
          $('.sim-origin', part).textContent = saved?.text || '';
          $('[data-filter]', part).checked = !!saved?.filter;
          refresh(part);
        }
        // The button that was pressed is gone.
        const at = Math.min(Number(index ?? battle[side].length - 1), battle[side].length - 1);
        $(`[data-side="${side}"][data-index="${at}"] [data-mine]`, fleets)?.focus();
      });
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        const battle = validatedBattle();
        if (!battle) return;
        clearStrategy();
        const atRevision = revision;
        withButtonLock($('[type="submit"]', form), async () => {
          feedback(form, '');
          try {
            const target = $('#simulation-result', root);
            const result = await send('/api/combat/simulate', battle);
            if (!form.isConnected || atRevision !== revision) return;
            target.innerHTML = simulationResult(result);
            $('h2', target).focus();
          } catch (error) { if (revision === atRevision) feedback(form, error.message, true); }
        });
      });
      planners?.(root, planet, planets, levels);
      finish(root);
    } catch (error) { failure(root, error, () => loadSimulator(root, planners)); }
  }
