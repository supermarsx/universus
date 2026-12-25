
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
    return '';
  }

  const simulatedName = (side, index) => (isGarrison(side, index) ? t('gameplay.simulator.garrison') : t(side === 'attackers' ? 'gameplay.simulator.attacker' : 'gameplay.simulator.holder', { number: side === 'attackers' ? index + 1 : index }));

  function simulatedFleet(fleet, side, index, count) {
    const key = `${side}-${index}`;
    const name = simulatedName(side, index);
    const field = (kind, name, label, value, max) => `<label for="${key}-${name}">${escapeHtml(label)}</label><input id="${key}-${name}" type="number" inputmode="numeric" min="0" max="${max}" step="1" placeholder="0" value="${value || ''}" data-${kind}="${name}">`;
    const check = (officer, label) => `<div class="field field-check"><input id="${key}-${officer}" type="checkbox" data-officer="${officer}"${fleet[officer] ? ' checked' : ''}><label for="${key}-${officer}">${escapeHtml(label)}</label></div>`;
    return `<fieldset class="panel" data-side="${side}" data-index="${index}"><legend class="sr-only">${escapeHtml(name)}</legend><div class="panel-heading"><h3>${escapeHtml(name)}</h3><div class="button-row"><button type="button" class="secondary compact-button" data-mine aria-label="${escapeHtml(t('gameplay.simulator.mine_named', { name }))}">${escapeHtml(t('gameplay.simulator.mine'))}</button>${count > 1 && !isGarrison(side, index) ? `<button type="button" class="secondary compact-button" data-remove aria-label="${escapeHtml(t('gameplay.simulator.remove_named', { name }))}">${escapeHtml(t('gameplay.simulator.remove'))}</button>` : ''}</div></div>
      <ul class="ship-grid">${unitsFor(side, index).map((unit) => `<li class="ship-tile"><span class="order-icon">${icon(`u-${unit}`)}</span>${field('unit', unit, unitName(unit), numeric(fleet.units[unit]), 1000000)}</li>`).join('')}</ul>
      <div class="cargo-row">${Object.entries(COMBAT_LEVELS).map(([level, tech]) => `<div class="field">${field('level', level, techName(tech), numeric(fleet[level]), 1000)}</div>`).join('')}</div>
      ${check('admiral', t('gameplay.simulator.admiral'))}${isGarrison(side, index) ? check('engineer', t('gameplay.simulator.engineer')) : ''}</fieldset>`;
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
          { label: t('gameplay.battle.unit'), html: ([key]) => `<span class="unit-name">${icon(`u-${key}`)}${escapeHtml(unitName(key))}</span>` },
          { label: t('gameplay.battle.before'), number: true, value: ([, unit]) => formatNumber(unit.start) },
          { label: t('gameplay.battle.lost_units'), number: true, value: ([, unit]) => formatNumber(unit.lost) },
          ...(rows.some(([, unit]) => unit.rebuilt) ? [{ label: t('gameplay.battle.rebuilt'), number: true, value: ([, unit]) => formatNumber(unit.rebuilt) }] : []),
          { label: t('gameplay.simulator.left'), number: true, value: ([, unit]) => formatNumber(unit.survived + unit.rebuilt) }
        ]
      })}${sum(fleet.loot) ? costList(fleet.loot) : ''}</section>`;
    };
    const end = { attacker: () => t('gameplay.simulator.attackers_win'), defender: () => t('gameplay.simulator.defenders_win'), draw: () => t('gameplay.battle.draw') }[result.winner]();
    return `<section class="battle-head"><h2 tabindex="-1">${escapeHtml(end)}</h2><p>${escapeHtml(t('gameplay.simulator.rounds', { count: numeric(result.rounds) }))}</p></section>
      <dl class="battle-facts">${facts.map(([label, value]) => `<div class="panel"><dt>${escapeHtml(label)}</dt><dd>${value}</dd></div>`).join('')}</dl>
      <div class="columns">${['attackers', 'defenders'].flatMap((side) => result[side].map((fleet, index) => table(fleet, side, index))).join('')}</div>`;
  }

  async function loadSimulator(root) {
    loading(root, t('gameplay.loading'));
    try {
      const [{ planet }, research] = await Promise.all([chosenPlanet(root), api('/api/research')]);
      const levels = Object.fromEntries(research.map((tech) => [ruleKey(tech.techId), tech.level]));
      const mine = (side, index) => fleetOf({ ...planet.defences, ...planet.ships }, levels, side, index);
      root.innerHTML = `<p>${escapeHtml(t('gameplay.simulator.about'))}</p><form method="post" id="simulator-form" novalidate><div id="simulated-fleets"></div>
        <section class="panel"><h2>${escapeHtml(t('gameplay.simulator.stock'))}</h2><div class="cargo-row">${RESOURCE_NAMES.map((name) => `<div class="field resource-${name}"><label for="stock-${name}">${icon(name)}${escapeHtml(RESOURCE_LABELS[name]())}</label><input id="stock-${name}" name="${name}" type="number" inputmode="numeric" min="0" step="1" placeholder="0"></div>`).join('')}</div><div class="field field-check"><input id="simulator-protection" type="checkbox" name="protection"><label for="simulator-protection">${escapeHtml(t('gameplay.simulator.protection'))}</label></div></section>
        <p class="form-feedback" role="status"></p><button type="submit">${icon('m-attack')}<span>${escapeHtml(t('gameplay.simulator.fight'))}</span></button></form><div id="simulation-result"></div>`;
      const form = $('#simulator-form', root);
      const fleets = $('#simulated-fleets', root);
      const draw = (battle) => {
        fleets.innerHTML = ['attackers', 'defenders'].map((side) => `<section class="order-section"><div class="panel-heading"><h2>${escapeHtml(t(`gameplay.battle.${side}`))}</h2>${battle[side].length < SIMULATED_FLEETS ? `<button type="button" class="secondary compact-button" data-add="${side}">${escapeHtml(t(side === 'attackers' ? 'gameplay.simulator.add_attacker' : 'gameplay.simulator.add_holder'))}</button>` : ''}</div>${battle[side].map((fleet, index) => simulatedFleet(fleet, side, index, battle[side].length)).join('')}</section>`).join('');
      };
      draw({ attackers: [mine('attackers', 0)], defenders: [emptyFleet()] });
      fleets.addEventListener('click', (event) => {
        const button = event.target.closest('button');
        if (!button) return;
        const battle = readSimulation(form);
        const { side, index } = button.closest('[data-side]')?.dataset ?? { side: button.dataset.add };
        if (button.dataset.add) battle[side].push(emptyFleet());
        else if (button.hasAttribute('data-mine')) battle[side][index] = mine(side, Number(index));
        else battle[side].splice(Number(index), 1);
        draw(battle);
        // The button that was pressed is gone.
        const at = Math.min(Number(index ?? battle[side].length - 1), battle[side].length - 1);
        $(`[data-side="${side}"][data-index="${at}"] input`, fleets)?.focus();
      });
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        const battle = readSimulation(form);
        const missing = simulationProblem(battle);
        if (missing) return feedback(form, missing, true);
        withButtonLock($('[type="submit"]', form), async () => {
          feedback(form, '');
          try {
            const target = $('#simulation-result', root);
            target.innerHTML = simulationResult(await send('/api/combat/simulate', battle));
            $('h2', target).focus();
          } catch (error) { feedback(form, error.message, true); }
        });
      });
      finish(root);
    } catch (error) { failure(root, error, () => loadSimulator(root)); }
  }
