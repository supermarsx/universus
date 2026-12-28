// The same synthetic system is used by both the map and the flight planner.
export function spaceViews({icon, escapeHtml: e, formats, colonies, players, portrait}) {
  const tiles = Object.keys(formats.shipyard[2]).filter(key=>!['excavator','solar_satellite'].includes(key)).map(key => {
    const name = key[0].toUpperCase() + key.slice(1).replaceAll('_', ' ');
    return `<div class="ship-tile">${portrait(key)}
      <label for="flight-${key}">${e(name)}</label>
      <button type="button" class="link-button" data-ship-max="${key}" aria-label="Select all ${name}"></button>
      <input id="flight-${key}" type="number" placeholder="0" min="0" inputmode="numeric" data-ship="${key}"></div>`;
  }).join('');
  const choices = [
    ['Transport','transport'], ['Deploy','deploy'], ['Attack','attack'], ['Expedition','expedition']
  ].map(([label,key])=>`<label class="mission-choice"><input type="radio" name="mission" value="${label}" ${key==='transport'?'checked':''}>${icon('m-'+key)}<span>${label}</span></label>`).join('');
  const cargo = ['Metal','Crystal','Deuterium'].map(key=>`<div class="field"><label for="cargo-${key}">${icon(key.toLowerCase())}${key}</label><input id="cargo-${key}" data-cargo type="number" inputmode="numeric" placeholder="0" min="0"></div>`).join('');
  const facts = [['Distance','distance','galaxy'],['Flight speed','velocity','stat-speed'],['Fuel · Deuterium','fuel','stat-fuel'],['Cargo capacity','capacity','stat-cargo']].map(([label,key,symbol])=>`<div>${icon(symbol)}<dt>${label}</dt><dd data-plan="${key}"></dd></div>`).join('');
  const fleet = `<section class="panel demo-flights">
      <div class="panel-heading"><h2>Fleet movements</h2><span class="status-chip" data-flight-count></span></div>
      <ul class="clean-list" data-flight-list></ul><p data-flight-empty>No ships in flight.</p>
      <p data-flight-notice role="status"></p><details data-log hidden><summary>Mission log</summary><ol></ol></details>
    </section>
    <form class="fleet-layout" data-flight-plan>
      <div class="fleet-steps">
        <section class="panel"><div class="panel-heading"><h2>1. Select ships</h2>
          <div class="button-row"><button type="button" class="secondary" data-ship-all>All ships</button>
          <button type="button" class="secondary" data-ship-clear>Clear</button></div></div>
          <p>Stationed at <strong data-origin></strong></p><div class="ship-grid">${tiles}</div></section>
        <section class="panel"><h2>2. Set a course</h2><div class="mission-grid">${choices}</div>
          <p class="mission-about" data-mission-note></p>
          <div class="field"><label for="flight-target">Destination</label><select id="flight-target" required></select></div>
          <div class="speed-field"><label for="flight-throttle">Engine power · <output for="flight-throttle">100%</output></label>
          <input type="range" min="10" max="100" step="10" value="100" id="flight-throttle"></div></section>
        <section class="panel" data-hold><h2>3. Load cargo</h2><div class="cargo-row">${cargo}</div></section>
      </div>
      <aside class="panel fleet-summary"><h2>Flight plan</h2><p data-course></p>
        <div class="arrival"><span>Time to destination</span><strong data-plan="time"></strong><small>Practice clock · 120× faster</small></div>
        <dl class="plan-facts">${facts}</dl>
        <p class="plan-hint" id="flight-hint" aria-live="polite"></p>
        <button type="submit" aria-describedby="flight-hint">${icon('fleet')}Dispatch fleet</button>
        <a href="#galaxy">${icon('galaxy')} Explore galaxy</a>
      </aside>
    </form>`;
  const galaxy = `<section class="panel demo-map" data-colonies="${e(JSON.stringify(colonies))}" data-pilots="${e(JSON.stringify(players))}">
    <div class="panel-heading"><h2 data-system-title>Star system</h2><span class="status-chip">Aurora · 2×</span></div>
    <form class="toolbar galaxy-controls">
      <button type="button" class="secondary" data-prev aria-label="Previous system">‹</button>
      <div class="field"><label for="demo-sector">Galaxy</label><input type="number" min="1" max="9" value="2" id="demo-sector" required></div>
      <div class="field"><label for="demo-system">System</label><input type="number" min="1" max="499" value="146" id="demo-system" required></div>
      <button type="submit">Go</button><button type="button" class="secondary" data-next aria-label="Next system">›</button>
      <div class="field own-target"><label for="demo-own">My colonies</label><select id="demo-own"></select></div>
    </form>
    <table><caption class="sr-only">Planet positions and fleet actions</caption><thead><tr>
      <th>Orbit</th><th>Planet</th><th>Commander</th><th>Alliance</th><th>Rank</th><th>Mission</th>
    </tr></thead><tbody></tbody></table>
    <p class="field-hint">You control eight colonies. Send supplies, deploy ships or raid a rival. Vacation planets are protected.</p>
  </section>`;
  return [['fleet','Fleet','fleet',fleet],['galaxy','Galaxy','galaxy',galaxy]];
}
