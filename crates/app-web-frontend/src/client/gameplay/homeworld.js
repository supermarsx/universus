  // --- The living picture of a planet or moon ---------------------------------

  /**
   * What stands in the picture, by what there is in the game (IMG-020). A thing
   * is shown from the first number of its steps on, never without it, and
   * always if it is there in that amount. The table is that of the
   * specification; `homeworld.test.mjs` holds it in both directions.
   */
  const SCENE_STEPS = {
    /** Units of metal, crystal and deuterium together, and the pieces shown. */
    debris: [[300, 3], [10000, 8], [100000, 16], [1000000, 28], [10000000, 44]],
    satellites: [[1, 1], [5, 2], [20, 4], [100, 7], [500, 12]],
    /** Of each kind of ship, defence or missile. */
    units: [[1, 1], [10, 2], [100, 3], [1000, 4]]
  };
  /** Most kinds of ships or defences side by side; the largest ones first. */
  const MOST_KINDS = 6;
  /** Fleets are seen from this many seconds before they arrive and after they leave. */
  const IN_SIGHT = 300;
  const stepOf = (name, amount) => SCENE_STEPS[name].findLast(([from]) => amount >= from)?.[1] ?? 0;

  /** Pieces of each resource: by its share, at least one from a tenth on. */
  function debrisPieces(debris) {
    const names = ['metal', 'crystal', 'deuterium'];
    const total = names.reduce((all, name) => all + numeric(debris?.[name]), 0);
    const pieces = stepOf('debris', total);
    if (!pieces) return [];
    const counts = names.map((name) => {
      const share = numeric(debris[name]) / total;
      return Math.max(share >= 0.1 ? 1 : 0, Math.round(share * pieces));
    });
    const largest = counts.indexOf(Math.max(...counts));
    counts[largest] += pieces - counts.reduce((all, count) => all + count, 0);
    return names.flatMap((name, index) => Array(Math.max(0, counts[index])).fill(name));
  }

  /** Kinds in the order of their size, with the number of pictures of each. */
  function unitsInPicture(units, order) {
    const present = new Map(presentUnits(units));
    return order.filter((key) => present.has(key)).slice(-MOST_KINDS).reverse()
      .map((key) => ({ key, count: present.get(key), shown: stepOf('units', present.get(key)) }));
  }

  /** The fleets at the place now, from the lists that the page shows as well. */
  function fleetsInPicture(at, kind, fleets, attacks, now) {
    const here = place(at);
    const own = (fleet, end) => (end === 'moon') === (kind === 'moon');
    const seen = [];
    for (const fleet of fleets || []) {
      const left = numeric(fleet.phaseDueAt) - now;
      const gone = now - numeric(fleet.departedAt);
      const comes = (fleet.status === 'outbound' && fleet.destination === here && own(fleet, fleet.targetKind))
        || (fleet.status === 'returning' && fleet.origin === here && own(fleet, fleet.originKind));
      if (comes && left > 0 && left <= IN_SIGHT) seen.push({ way: 'arriving', at: 1 - left / IN_SIGHT, id: fleet.fleetId });
      else if (fleet.status === 'outbound' && fleet.origin === here && own(fleet, fleet.originKind) && gone >= 0 && gone <= IN_SIGHT) seen.push({ way: 'leaving', at: 1 - gone / IN_SIGHT, id: fleet.fleetId });
      else if (fleet.status === 'holding' && fleet.destination === here && own(fleet, fleet.targetKind)) seen.push({ way: 'holding', at: 1, id: fleet.fleetId });
    }
    for (const attack of attacks || []) {
      const left = numeric(attack.at) - now;
      if (!attack.missiles && attack.ownTarget && place(attack.target) === here && own(attack, attack.target.kind) && left > 0 && left <= IN_SIGHT) seen.push({ way: 'hostile', at: 1 - left / IN_SIGHT, id: `x${attack.at}` });
    }
    return seen;
  }

  /**
   * Everything of the place that can be seen, as groups. Each is one link, with
   * a text for those who do not see the picture. `spot` says where it is: in
   * orbit, on the ground, or both.
   */
  function thingsInPicture({ at, kind, moon, parent, fleets, attacks, builds, units }, now) {
    const things = [];
    const add = (name, text, path, spot, sprites) => things.push({ name, text, path, spot, sprites });
    if (kind === 'planet' && moon) add('moon', t('gameplay.home.moon', { name: moon.name }), `/moons?moon=${id(moon.id)}`, 'both', []);
    if (kind === 'moon' && parent) add('parent', t('gameplay.home.planet', { name: parent.name }), '/overview', 'both', []);
    const pieces = debrisPieces(at.debris);
    if (pieces.length) {
      const amounts = ['metal', 'crystal', 'deuterium'].filter((name) => numeric(at.debris[name]) > 0)
        .map((name) => t('gameplay.amount_of', { amount: numeric(at.debris[name]), name: resourceName(name) }));
      add('debris', t('gameplay.home.debris', { amounts: listFormat.format(amounts) }), `/fleet?mission=harvest&to=${placeKey(at)}&kind=debris`, 'both', pieces.map((name, index) => ({ key: `debris_${name}_${1 + index % 4}`, symbol: 'debris', resource: name })));
    }
    const counted = (group) => listFormat.format(group.map(({ key, count }) => t('gameplay.count_of', { amount: count, name: unitName(key) })));
    const drawn = (group) => group.flatMap(({ key, shown }) => Array(shown).fill({ key, symbol: `u-${key}` }));
    const satellites = numeric(new Map(presentUnits(at.ships)).get('solar_satellite'));
    if (satellites) add('satellites', t('gameplay.count_of', { amount: satellites, name: unitName('solar_satellite') }), kind === 'moon' ? `/moons?moon=${id(at.id)}&tab=units` : '/shipyard', 'both', Array(stepOf('satellites', satellites)).fill({ key: 'solar_satellite', symbol: 'u-solar_satellite' }));
    const ships = unitsInPicture(at.ships, SHIPS_BY_SIZE);
    if (ships.length) add('ships', counted(ships), kind === 'moon' ? `/fleet?from=moon-${id(at.id)}` : '/fleet', 'orbit', drawn(ships));
    for (const fleet of fleetsInPicture(at, kind, fleets, attacks, now)) {
      const text = { arriving: () => t('gameplay.home.arriving'), leaving: () => t('gameplay.home.leaving'), holding: () => t('gameplay.home.holding'), hostile: () => t('gameplay.home.hostile') }[fleet.way]();
      // Which ships fly is not in the list, so it is a symbol and no picture of a ship.
      add(`fleet-${fleet.id}`, text, '/fleet', 'orbit', [{ key: '', symbol: fleet.way === 'hostile' ? 'm-attack' : 'fleet', way: fleet.way }]);
      things.at(-1).fleet = fleet;
    }
    const own = (path) => (kind === 'moon' ? `/moons?moon=${id(at.id)}${path === '/buildings' ? '' : '&tab=units'}` : path);
    const order = (builds || []).find(isRunning);
    if (order) add('building', order.isDemolition ? buildingOrderTitle(order) : t('gameplay.home.building', { what: buildingOrderTitle(order) }), own('/buildings'), 'ground', [{ key: 'site_1', symbol: 'buildings' }]);
    const yard = (units || []).find(isRunning);
    if (yard) add('yard', t('gameplay.home.yard', { what: t('gameplay.count_of', { amount: numeric(yard.count ?? yard.quantity), name: unitName(yard.shipType ?? yard.itemType) }) }), own('/shipyard'), 'ground', [{ key: 'slip_busy', symbol: 'shipyard' }]);
    if (kind === 'moon') {
      const special = ['lunar_base', 'sensor_phalanx', 'jump_gate'].filter((key) => numeric(at.buildings?.[camel(key)]) > 0);
      if (special.length) add('buildings', listFormat.format(special.map((key) => t('gameplay.home.level_of', { name: buildingName(key), level: numeric(at.buildings[camel(key)]) }))), own('/buildings'), 'ground', special.map((key) => ({ key, symbol: `b-${key}` })));
    }
    const guns = unitsInPicture(at.defences, DEFENCES);
    if (guns.length) add('defences', counted(guns), own('/defences'), 'ground', drawn(guns));
    const rockets = unitsInPicture(at.missiles, MISSILES);
    if (rockets.length) add('missiles', counted(rockets), '/missiles', 'ground', drawn(rockets));
    return things;
  }
  const SHIPS_BY_SIZE = ['espionage_probe', 'light_fighter', 'heavy_fighter', 'small_cargo', 'large_cargo', 'surveyor', 'recycler', 'colony_ship', 'cruiser', 'bomber', 'battlecruiser', 'battleship', 'destroyer', 'salvager', 'deathstar'];

  /**
   * The box around the pieces of a group, and where each piece is within it.
   * Pieces have their middle and their height in shares of the picture, which
   * is 8 by 3. `least` is the smallest box, as shares too, so that a finger or
   * a pointer can hit it.
   */
  function groupBox(pieces, least = [0, 0]) {
    const span = (axis, half, smallest) => {
      const from = Math.min(...pieces.map((piece) => piece[axis] - half(piece)));
      const to = Math.max(...pieces.map((piece) => piece[axis] + half(piece)));
      const length = Math.max(to - from, smallest);
      const start = (from + to - length) / 2;
      return [Math.min(Math.max(0, start), Math.max(0, 1 - length)), length];
    };
    const [left, width] = span('x', ({ size }) => size * 0.1875, least[0]);
    const [top, height] = span('y', ({ size }) => size / 2, least[1]);
    return { left, top, width, height, pieces: pieces.map(({ x, y, size }) => ({ x: (x - left) / width, y: (y - top) / height, size: size / height })) };
  }

  /**
   * Moves a group below a moon or planet that it would cover, as far as the
   * part that is seen reaches: down to `lowest`. Its pieces stay together.
   */
  function clearOf(pieces, body, lowest) {
    if (!body || !pieces.length) return pieces;
    const { left, top, width, height } = groupBox(pieces);
    const half = body.size * 0.1875;
    const apart = left >= body.x + half || left + width <= body.x - half || top >= body.y + body.size / 2 || top + height <= body.y - body.size / 2;
    if (apart) return pieces;
    const down = Math.max(0, Math.min(body.y + body.size / 2 + 0.02 - top, lowest - top - height));
    return pieces.map((piece) => ({ ...piece, y: piece.y + down }));
  }

  /** Ships at anchor: a loose group, the large ones a little larger. */
  const anchorage = (index, least) => ({
    degrees: 162 + (index * 7) % 19,
    away: 0.06 + ((index * 11) % 17) * 0.015,
    size: Math.max(least, 0.044 - index * 0.0008)
  });

  /**
   * A place for a fleet that no other fleet stands on: two that left together
   * would cover each other. `taken` are the places of the others, `room` is how
   * much each needs, in heights of the picture, and `hold` keeps a place within
   * the part that is seen. Keep the whole touch target clear of the links
   * already drawn, even when the sprite itself is smaller.
   */
  function freeSpot(spot, taken, room, hold = (at) => at, links = []) {
    const clear = (at) => taken.every((other) => Math.max(Math.abs(at.x - other.x) * 8 / 3, Math.abs(at.y - other.y)) >= room * 0.999);
    const origin = hold(spot);
    let spare;
    for (const column of [0, -1, 1, -2, 2, -3, 3, -4, 4]) {
      for (const row of [0, 1, -1, 2, -2, 3, -3, 4, -4]) {
        const at = hold({ ...spot, x: origin.x + column * room * 0.375, y: origin.y + row * room });
        if (!clear(at)) continue;
        spare ??= at;
        if (links.every(({ left, top, width, height }) =>
          at.x + room * 0.1875 <= left || at.x - room * 0.1875 >= left + width ||
          at.y + room / 2 <= top || at.y - room / 2 >= top + height)) return at;
      }
    }
    return spare ?? origin;
  }

  /**
   * Where the bright points of a picture are, to let exactly those live: stars
   * and windows, glints on water, molten rock. `data` is RGBA. The numbers of
   * the points are bounded, so that a page costs the same on every planet.
   */
  function livingPoints({ data, width, height }, { horizon, orbit }) {
    const points = { lights: [], glints: [], embers: [] };
    const most = { lights: 90, glints: 60, embers: 26 };
    const seen = { lights: 0, glints: 0, embers: 0 };
    const bright = (index) => data[index] * 0.3 + data[index + 1] * 0.59 + data[index + 2] * 0.11;
    const roll = (value) => { const x = Math.sin(value * 12.9898) * 43758.5453; return x - Math.floor(x); };
    const keep = (kind, point) => {
      seen[kind] += 1;
      if (points[kind].length < most[kind]) points[kind].push(point);
      else {
        const slot = Math.floor(roll(seen[kind] + point.x) * seen[kind]);
        if (slot < most[kind]) points[kind][slot] = point;
      }
    };
    for (let y = 2; y < height - 2; y += 2) {
      for (let x = 2; x < width - 2; x += 2) {
        const index = (y * width + x) * 4;
        const light = bright(index);
        const [red, green, blue] = [data[index], data[index + 1], data[index + 2]];
        const at = { x: x / width, y: y / height, colour: `${red},${green},${blue}` };
        if (red > 190 && red > green * 1.5 && green > blue * 1.1) { if (!(x % 8) && !(y % 8)) keep('embers', at); continue; }
        if (light < 95) continue;
        const around = Math.max(bright(index - 12), bright(index + 12), bright(index - width * 8), bright(index + width * 8));
        if (around < light * 0.42) keep('lights', at);
        else if (!orbit && y / height > horizon + 0.04 && light > 205 && blue > red * 0.62 && around < light * 0.9) keep('glints', at);
      }
    }
    return points;
  }

  const utcTime = new Intl.DateTimeFormat(language, {
    timeZone: 'UTC', hourCycle: 'h23', hour: '2-digit', minute: '2-digit', second: '2-digit'
  });
  const utcDate = new Intl.DateTimeFormat(language, { timeZone: 'UTC', day: 'numeric', month: 'short' });

  // Project a great circle onto the globe. At quarter phase the ellipse
  // becomes a line. Disc radii match the square textures in globe/mod.rs.
  function parentShadow({ lit, right }, ringed) {
    if (lit >= 1) return '';
    const r = ringed ? 27.2 : 41.4;
    const edge = right ? 0 : 1;
    const arc = lit < 0.5 ? edge : 1 - edge;
    const width = (Math.abs(1 - 2 * lit) * r).toFixed(3);
    return `M0 -${r}A${r} ${r} 0 0 ${edge} 0 ${r}A${width} ${r} 0 0 ${arc} 0 -${r}Z`;
  }

  function sunTimes(place) {
    if (place?.day?.tidallyLocked) return { icon: 'phase-dusk', title: t('gameplay.home.twilight'), text: t('gameplay.home.locked') };
    const events = daytime.events(place);
    if (!events) return null;
    const now = serverNow();
    const time = (ms) => {
      const date = Math.floor(ms / 86400000) === Math.floor(now / 86400000) ? '' : utcDate.format(ms) + ' ';
      return date + utcTime.format(ms);
    };
    const windowOf = ({ begins, ends }) => `${time(begins)} – ${time(ends)}`;
    return {
      icon: 'clock', title: `${t('shell.server_time')} · ${utcTime.resolvedOptions().timeZone}`,
      ...(place.day.moon ? { note: t('gameplay.home.parent_light', { percent: Math.round(daytime.parentPhase(place, { actual: true }).lit * 100) }) } : {}),
      rows: [
        [t('gameplay.home.sunrise'), time(events.dawn.middle)],
        [t('gameplay.home.dawn'), windowOf(events.dawn)],
        [t('gameplay.home.sunset'), time(events.dusk.middle)],
        [t('gameplay.home.dusk'), windowOf(events.dusk)]
      ]
    };
  }

  // IMG-022. Only the server can supply a readable local battle. All windows
  // start at the fight itself, including when revisiting an open overview.
  function battleAftermath(planet, now) {
    const fought = numeric(planet?.latestBattleAt);
    const age = now - fought;
    if (!(fought > 0) || age < 0 || age >= 21600) return null;
    const shield = age < 10 && presentUnits(planet.defences).some(([name]) => ['small_shield_dome', 'large_shield_dome'].includes(name));
    return { smoke: age < 1800, shield, remaining: (shield ? 10 : age < 1800 ? 1800 : 21600) - age };
  }

  const homeworld = (() => {
    const KEY = 'universus.homeworld';
    /** Pictures a second of the small lights. Clouds and debris are moved by the style sheet. */
    const RATE = 12;
    const kept = (() => { try { return JSON.parse(window.sessionStorage.getItem(KEY)) || {}; } catch (_) { return {}; } })();
    const choice = { view: kept.view === 'ground' ? 'ground' : 'orbit' };
    const viewFor = (state) => state.kind === 'moon' ? choice.view : 'orbit';
    /** The one picture of this tab. Its element outlives a page that draws itself anew. */
    let scene = null;

    const remember = () => { try { window.sessionStorage.setItem(KEY, JSON.stringify(choice)); } catch (_) { /* private mode */ } };
    const still = () => !moves() || navigator.connection?.saveData === true;
    const fieldsOf = (view, look) => ({
      orbit: { day: ['bannerUrl', 'bannerLargeUrl'], night: ['bannerNightUrl', 'bannerNightLargeUrl'] },
      ground: { day: ['surfaceUrl', 'surfaceLargeUrl'], night: ['surfaceNightUrl', 'surfaceNightLargeUrl'] }
    }[view][look]);
    const partName = (part) => ({ twilight: () => t('gameplay.home.twilight'), day: () => t('gameplay.home.day'), dusk: () => t('gameplay.home.dusk'), night: () => t('gameplay.home.night'), dawn: () => t('gameplay.home.dawn') }[part]());
    function sentence(state, part) {
      const { at } = state;
      const values = { name: at.name, time: partName(part) };
      if (viewFor(state) === 'orbit') return t('gameplay.home.from_orbit', { ...values });
      return at.scenery?.solid === false ? t('gameplay.home.from_clouds', { ...values }) : t('gameplay.home.from_ground', { ...values });
    }

    /** The place of the picture in a page. `start` fills it. */
    const html = () => '<div class="homeworld" data-homeworld></div>';

    function controls(state) {
      const { at } = state;
      const radio = (group, value, text, checked) => `<label><input type="radio" name="scene-${group}" value="${value}"${checked ? ' checked' : ''}><span>${escapeHtml(text)}</span></label>`;
      const ground = at.scenery?.solid === false ? t('gameplay.home.clouds') : t('gameplay.home.ground');
      const views = state.kind === 'moon' ? `<fieldset class="segmented"><legend class="sr-only">${escapeHtml(t('gameplay.home.view'))}</legend>${radio('view', 'orbit', t('gameplay.home.orbit'), choice.view === 'orbit')}${radio('view', 'ground', ground, choice.view === 'ground')}</fieldset>` : '';
      return views;
    }

    function build(state) {
      const element = document.createElement('div');
      element.className = 'homeworld';
      element.dataset.homeworld = '';
      element.innerHTML = `<div class="scene-frame"><div class="scene-stage"><div class="scene-pictures"></div><ul class="scene-things is-far"></ul><div class="scene-clouds" hidden></div><div class="scene-impact" aria-hidden="true" hidden><span></span></div><canvas class="scene-lights" aria-hidden="true"></canvas><ul class="scene-things is-near"></ul></div><ul class="scene-things is-ground"></ul></div><div class="scene-controls">${controls(state)}</div><p class="sr-only" role="status" data-said></p>`;
      const own = { element, state, stops: [], points: null, frame: 0, timer: 0, inView: true, drawn: '' };
      element.querySelector('.scene-controls').addEventListener('change', (event) => {
        const { name, value } = event.target;
        if (name === 'scene-view' && state.kind === 'moon') { choice.view = value; remember(); show(own); }
        $('[data-said]', element).textContent = sentence(own.state, daytime.at(own.state.at).part);
      });
      // How the picture is shown is no order in a form: the page goes on renewing itself.
      element.querySelector('.scene-controls').addEventListener('input', (event) => event.stopPropagation());
      return own;
    }

    /**
     * The still pictures: that of the hour, and in dusk and dawn both. One that
     * is no longer wanted stays below until the new one is ready.
     */
    function showPictures(own, looks, alt) {
      const holder = $('.scene-pictures', own.element);
      const keys = looks.map((look) => `${look} ${own.state.at[fieldsOf(viewFor(own.state), look)[0]]}`);
      const wanted = keys.join();
      looks.forEach((look, index) => {
        let item = $$('.scene-picture', holder).find(({ dataset }) => dataset.key === keys[index]);
        if (!item) {
          const [field, wide] = fieldsOf(viewFor(own.state), look);
          item = document.createElement('div');
          item.className = 'scene-picture is-new';
          item.dataset.key = keys[index];
          item.dataset.look = look;
          item.innerHTML = pictures.html(own.state.at, field, { width: 1280, height: 480, wide, sizes: '(min-width: 900px) calc(100vw - 18rem), 100vw' });
          holder.append(item);
        }
        item.classList.remove('is-old');
        const image = $('img', item);
        if (image) image.alt = index ? '' : alt;
      });
      if (own.drawn === wanted) return;
      own.drawn = wanted;
      own.points = null;
      const fresh = $$('.scene-picture', holder).filter(({ dataset }) => keys.includes(dataset.key));
      $$('.scene-picture', holder).filter((item) => !fresh.includes(item)).forEach((item) => {
        item.classList.add('is-old');
        const image = $('img', item);
        if (image) image.alt = '';
      });
      const images = fresh.map((item) => $('img', item)).filter(Boolean);
      Promise.all(images.map((image) => image.decode().catch(() => {}))).then(() => {
        if (own.drawn !== wanted) return;
        fresh.forEach((item) => item.classList.remove('is-new'));
        window.setTimeout(() => $$('.scene-picture.is-old', holder).forEach((item) => item.remove()), 900);
        prepare(own, wanted);
        // The real picture may take the place of a stand-in later.
        images[0]?.addEventListener('load', () => { if (own.drawn === wanted) prepare(own, wanted); });
      });
    }

    let clockPlace;
    registerTip('sun-times', () => sunTimes(clockPlace));

    function statusClock() {
      const clock = $('.app .site-footer [data-server-clock]')?.closest('p');
      if (!clock || $('.site-footer [data-sun-times]')) return;
      clock.insertAdjacentHTML('afterend', `<button type="button" class="tip-word scene-phase" data-sun-times${tipLive('sun-times')}><span data-phase-icon></span><span data-phase-name></span></button>`);
      const badge = clock.nextElementSibling;
      const update = ({ part }) => {
        if (badge.dataset.phase === part) return;
        badge.dataset.phase = part;
        const symbols = { twilight: 'phase-dusk', day: 'phase-day', night: 'phase-night', dawn: 'phase-dawn', dusk: 'phase-dusk' };
        $('[data-phase-icon]', badge).innerHTML = icon(symbols[part]);
        const name = partName(part);
        $('[data-phase-name]', badge).textContent = name;
        badge.setAttribute('aria-label', `${t('shell.server_time')} · ${name}`);
      };
      let stop;
      function follow(place) {
        stop?.();
        clockPlace = place;
        badge.hidden = !place?.day;
        if (badge.hidden) return;
        const actual = { actual: true };
        update(daytime.at(place, actual));
        stop = daytime.watch(place, update, actual);
      }
      document.addEventListener('universus:clock-place', event => follow(event.detail));
      follow(colony.current);
    }

    function show(own) {
      const { at } = own.state;
      const { part, night } = daytime.at(at);
      const looks = night > 0 && night < 1 ? ['day', 'night'] : [night ? 'night' : 'day'];
      showPictures(own, looks, sentence(own.state, part));
      own.element.style.setProperty('--night', night.toFixed(3));
      own.element.dataset.view = viewFor(own.state);
      own.element.dataset.time = looks.length > 1 ? 'between' : looks[0];
      const clouds = $('.scene-clouds', own.element);
      clouds.hidden = viewFor(own.state) !== 'ground' || !(numeric(at.scenery?.clouds) > 0.05);
      own.element.style.setProperty('--clouds', Math.min(0.55, numeric(at.scenery?.clouds)).toFixed(2));
      arrange(own);
      move(own);
    }

    /** One group: a link, with its pictures or, until they are drawn, symbols. */
    function thingHtml(own, thing, look) {
      const other = { moon: own.state.moon, parent: own.state.parent }[thing.name];
      const globeOf = () => {
        // The parent is phased by the moon's clock over its daylight texture.
        const dark = thing.name !== 'parent' && daytime.look(other) === 'night' && other?.globeNightUrl;
        const field = dark ? 'globeNightUrl' : thing.name === 'parent' ? 'globeUrl' : 'globe256Url';
        const large = !dark && thing.name === 'parent' ? 'globe1024Url' : '';
        const image = pictures.html(other, field, { width: 256, height: 256, lazy: true });
        if (thing.name !== 'parent') return image;
        const texture = large && window.devicePixelRatio > 1.5 ? pictures.html(other, large, { width: 256, height: 256, lazy: true }) : image;
        return texture + '<svg class="scene-terminator" aria-hidden="true" viewBox="-50 -50 100 100"><path/></svg>';
      };
      const sprite = ({ key, symbol, resource = '', way = '' }, index) => {
        const path = typeof art === 'undefined' || !key ? '' : safeAssetPath(art.url(`layer-${key}-${look}`));
        return `<span class="scene-sprite${path ? '' : ' is-symbol'}" data-index="${index}"${resource ? ` data-resource="${resource}"` : ''}${way ? ` data-way="${way}"` : ''}>${path ? `<img src="${escapeHtml(path)}" alt="" width="64" height="64" loading="lazy" decoding="async">` : icon(symbol)}</span>`;
      };
      const tip = typeof tipCard === 'undefined' ? '' : tipCard({ title: thing.text });
      return `<li class="scene-thing" data-thing="${escapeHtml(thing.name.split('-')[0])}" data-key="${escapeHtml(thing.name)}"><a href="${escapeHtml(thing.path)}"${tip ? ` ${tip}` : ''}><span class="sr-only">${escapeHtml(thing.text)}</span>${other ? globeOf() : thing.sprites.map(sprite).join('')}</a></li>`;
    }

    /** Shares of the picture for a point at an angle around the planet. */
    function around(view, degrees, distance) {
      const angle = degrees * Math.PI / 180;
      const radius = numeric(view.discRadius) * distance;
      return [numeric(view.discX) + Math.cos(angle) * radius * 0.375, numeric(view.discY) - Math.sin(angle) * radius];
    }

    function sizeOfOther(own, name) {
      const { at, moon, parent } = own.state;
      const share = name === 'moon' ? numeric(moon.diameter) / Math.max(1, numeric(at.diameter)) : numeric(parent.diameter) / Math.max(1, numeric(at.diameter));
      const radius = numeric(at.scenery?.discRadius) || 0.7;
      // Farther away than the planet below, so smaller than side by side.
      if (name === 'moon') return viewFor(own.state) === 'orbit' ? Math.min(0.30, Math.max(0.07, radius * share * 0.55)) : Math.min(0.20, Math.max(0.08, share * 0.24));
      return viewFor(own.state) === 'orbit' ? Math.min(0.46, Math.max(0.26, share * 0.12)) : Math.min(0.44, Math.max(0.34, share * 0.12));
    }

    /** Puts every thing where it belongs, and leaves out what is not there. */
    function arrange(own) {
      const { at } = own.state;
      const now = serverNow() / 1000;
      const look = daytime.look(at);
      const things = thingsInPicture(own.state, now);
      const orbit = viewFor(own.state) === 'orbit';
      const view = at.scenery || { discX: 0.73, discY: 0.66, discRadius: 0.75, horizon: 0.47 };
      const shown = things.filter(({ spot }) => spot === 'both' || spot === viewFor(own.state));
      const layerOf = ({ name, spot }) => (spot === 'ground' ? 'is-ground' : ['moon', 'parent'].includes(name) ? 'is-far' : 'is-near');
      const mark = JSON.stringify([viewFor(own.state), look, daytime.look(own.state.moon), shown.map(({ name, text, sprites }) => [name, text, sprites.length]), own.state.moon?.globe256Url, own.state.parent?.globeUrl]);
      if (mark !== own.mark) {
        own.mark = mark;
        const focused = document.activeElement?.closest?.('[data-key]')?.dataset.key;
        ['is-far', 'is-near', 'is-ground'].forEach((layer) => {
          const list = $(`.scene-things.${layer}`, own.element);
          const items = shown.filter((thing) => layerOf(thing) === layer);
          list.innerHTML = items.map((thing) => thingHtml(own, thing, look)).join('');
          list.hidden = !items.length;
        });
        if (focused) $$('[data-key]', own.element).find((item) => item.dataset.key === focused)?.querySelector('a').focus({ preventScroll: true });
      }
      // A narrow or a flat frame shows only the middle of the picture. Nothing may be cut off there.
      const frame = $('.scene-frame', own.element);
      const stage = $('.scene-stage', own.element);
      const cut = (inner, outer) => (outer > 0 ? Math.max(0, (outer - inner) / 2 / outer) : 0);
      const [cutX, cutY] = [cut(frame.clientWidth, stage.clientWidth), cut(frame.clientHeight, stage.clientHeight)];
      const within = (value, edge) => Math.min(1 - edge, Math.max(edge, value));
      const held = (x, y, size) => ({ x: within(x, cutX + size * 0.1875 + 0.005), y: within(y, cutY + size / 2 + 0.01), size });
      const set = (node, values) => Object.entries(values).forEach(([name, value]) => node.style.setProperty(`--${name}`, value.toFixed(4)));
      const impact = $('.scene-impact', stage);
      const damage = own.state.kind === 'planet' && battleAftermath(at, now);
      impact.hidden = !damage;
      own.effectDelay = damage ? Math.ceil(damage.remaining * 1000) : Infinity;
      if (damage) {
        const [x, y] = around(view, 152, 0.47);
        set(impact, { x, y });
        impact.classList.toggle('has-smoke', damage.smoke);
        impact.classList.toggle('has-shield', damage.shield);
      }
      const least = [28 / Math.max(28, stage.clientWidth), 28 / Math.max(28, stage.clientHeight)];
      const sway = at.day?.lengthSeconds ? Math.sin(now / numeric(at.day.lengthSeconds) * 2 * Math.PI) : 0;
      const outside = view.ringed ? 2.05 : 1.12;
      const fleetSpots = [];
      const links = [];
      // The moon or planet in the sky. It comes first in the list of things.
      let body = null;
      for (const thing of shown) {
        const node = $$('[data-key]', own.element).find((item) => item.dataset.key === thing.name);
        if (!node || layerOf(thing) === 'is-ground') continue;
        const sprites = $$('.scene-sprite', node);
        const spots = [];
        if (thing.name === 'moon' || thing.name === 'parent') {
          const size = sizeOfOther(own, thing.name);
          const [x, y] = orbit ? around(view, 152 + sway * 14, outside + 0.24 + size / numeric(view.discRadius) / 2) : [view.sunRight ? 0.30 + sway * 0.05 : 0.70 - sway * 0.05, (thing.name === 'parent' ? 0.025 : 0.10) + size / 2];
          body = held(x, y, size);
          set(node, body);
          if (thing.name === 'parent') {
            const shadow = $('.scene-terminator path', node);
            const path = parentShadow(daytime.parentPhase(at), own.state.parent?.scenery?.ringed);
            if (shadow && shadow.getAttribute('d') !== path) shadow.setAttribute('d', path);
          }
          links.push(groupBox([body]));
        } else if (thing.name === 'debris') {
          sprites.forEach((sprite, index) => {
            const roll = (salt) => { const value = Math.sin((index + 1) * 78.233 + salt * 37.719) * 43758.5453; return value - Math.floor(value); };
            const [x, y] = orbit ? around(view, 182 + roll(1) * 34, outside + 0.08 + roll(2) * 0.26) : [0.36 + roll(1) * 0.28, 0.05 + roll(2) * 0.13];
            spots.push(held(x, y, (orbit ? 0.030 : 0.018) + roll(3) * (orbit ? 0.030 : 0.014)));
            sprite.style.setProperty('--turn', `${Math.round(roll(4) * 360)}deg`);
          });
        } else if (thing.name === 'satellites') {
          sprites.forEach((sprite, index) => {
            const [x, y] = orbit ? around(view, 100 + (index * 53) % 47, outside + 0.02 + (index % 3) * 0.035) : [0.14 + ((index * 0.37) % 0.72), 0.05 + (index % 4) * 0.045];
            spots.push(held(x, y, orbit ? 0.050 : 0.022));
          });
        } else if (thing.name === 'ships') {
          sprites.forEach((sprite, index) => {
            const { degrees, away, size } = anchorage(index, 12 / Math.max(28, stage.clientHeight));
            spots.push(held(...around(view, degrees, outside + away), size));
          });
          spots.splice(0, spots.length, ...clearOf(spots, body, 1 - cutY - 0.01));
        } else if (thing.fleet) {
          const [toX, toY] = around(view, 170, outside + 0.05);
          const from = thing.fleet.way === 'leaving' ? [0.10, 0.62] : [0.06, 0.16];
          const share = thing.fleet.at;
          const spot = { x: from[0] + (toX - from[0]) * share, y: from[1] + (toY - from[1]) * share, size: 0.075 };
          const room = Math.max(spot.size, least[1]);
          spots.push(freeSpot(spot, fleetSpots, room, ({ x, y, size }) => ({ ...held(x, y, room), size }), links));
          fleetSpots.push(spots[0]);
        }
        if (!spots.length) continue;
        const { pieces, ...box } = groupBox(spots, least);
        if (!thing.fleet) links.push(box);
        const link = $('a', node);
        set(link, box);
        // Where groups overlap, the smaller one stays within reach.
        link.style.zIndex = String(Math.round((1 - box.width * box.height) * 100));
        pieces.forEach((piece, index) => set(sprites[index], piece));
      }
      own.near = shown.some(({ fleet }) => fleet && fleet.way !== 'holding');
      describe(own, shown);
    }

    /** What stands in the picture, in one sentence. The picture's own text says which view and hour it is. */
    function describe(own, things) {
      const text = $('[data-described]', own.element) || (() => {
        const node = document.createElement('p');
        node.className = 'sr-only';
        node.dataset.described = '';
        own.element.append(node);
        return node;
      })();
      const whole = things.length ? t('gameplay.home.things', { things: listFormat.format(things.map((thing) => thing.text)) }) : t('gameplay.home.nothing');
      if (text.textContent !== whole) text.textContent = whole;
    }

    /** Finds the lights of the picture that is shown. Runs when the page has nothing else to do. */
    function prepare(own, wanted) {
      const idle = window.requestIdleCallback || ((run) => window.setTimeout(run, 200));
      idle(() => {
        const image = $('.scene-picture:not(.is-old) img', own.element);
        if (own.drawn !== wanted || !image?.naturalWidth) return;
        const small = document.createElement('canvas');
        [small.width, small.height] = [640, 240];
        const context = small.getContext('2d', { willReadFrequently: true });
        context.drawImage(image, 0, 0, small.width, small.height);
        own.points = livingPoints(context.getImageData(0, 0, small.width, small.height), { horizon: numeric(own.state.at.scenery?.horizon) || 0.47, orbit: viewFor(own.state) === 'orbit' });
        move(own);
      });
    }

    function paint(own, time) {
      const canvas = $('.scene-lights', own.element);
      const context = canvas.getContext('2d');
      const { width, height } = canvas;
      context.clearRect(0, 0, width, height);
      const wave = (index, slowest, quickest) => {
        const period = quickest + ((index * 0.618) % 1) * (slowest - quickest);
        return Math.sin(time / 1000 / period * 2 * Math.PI + index * 2.4);
      };
      const { lights = [], glints = [], embers = [] } = own.points || {};
      const dot = (point, radius, colour) => {
        context.fillStyle = colour;
        context.beginPath();
        context.arc(point.x * width, point.y * height, radius, 0, 2 * Math.PI);
        context.fill();
      };
      const scale = width / 1280;
      lights.forEach((point, index) => {
        const strength = wave(index, 7, 2.6);
        dot(point, 1.7 * scale, strength > 0 ? `rgba(${point.colour},${(strength * 0.55).toFixed(2)})` : `rgba(4,5,12,${(-strength * 0.40).toFixed(2)})`);
      });
      glints.forEach((point, index) => dot(point, 2.1 * scale, `rgba(255,250,236,${(Math.max(0, wave(index, 4, 1.6)) * 0.55).toFixed(2)})`));
      embers.forEach((point, index) => {
        const radius = 34 * scale;
        const glow = context.createRadialGradient(point.x * width, point.y * height, 0, point.x * width, point.y * height, radius);
        glow.addColorStop(0, `rgba(${point.colour},${(0.10 + wave(index, 9, 4.5) * 0.09).toFixed(3)})`);
        glow.addColorStop(1, `rgba(${point.colour},0)`);
        context.fillStyle = glow;
        context.fillRect(point.x * width - radius, point.y * height - radius, radius * 2, radius * 2);
      });
      storm(own, context, width, height, time);
    }

    /** Lightning deep in the clouds of a giant or a clouded world, at night: a soft glow that comes and goes in two seconds, never a flash. */
    function storm(own, context, width, height, time) {
      const { at } = own.state;
      const view = at.scenery;
      if (!view || daytime.look(at) !== 'night' || !(view.solid === false || numeric(view.clouds) > 0.75)) return;
      const round = Math.floor(time / 7000);
      const age = (time % 7000) / 2000;
      if (age >= 1) return;
      const roll = (salt) => { const value = Math.sin(round * 91.7 + salt * 17.3) * 43758.5453; return value - Math.floor(value); };
      const [x, y] = viewFor(own.state) === 'orbit' ? around(view, roll(1) * 360, 0.15 + roll(2) * 0.6) : [roll(1), numeric(view.horizon) + (view.solid === false ? roll(2) * 0.3 : -roll(2) * 0.2)];
      const radius = height * (0.05 + roll(3) * 0.06);
      const glow = context.createRadialGradient(x * width, y * height, 0, x * width, y * height, radius);
      glow.addColorStop(0, `rgba(205,214,255,${(Math.sin(age * Math.PI) ** 2 * 0.30).toFixed(3)})`);
      glow.addColorStop(1, 'rgba(205,214,255,0)');
      context.fillStyle = glow;
      context.fillRect(x * width - radius, y * height - radius, radius * 2, radius * 2);
    }

    /** Starts what moves, or leaves everything still: for calm, a hidden tab, or out of view. */
    function move(own) {
      window.cancelAnimationFrame(own.frame);
      window.clearTimeout(own.timer);
      const alive = own.element.isConnected && scene === own;
      const moving = alive && own.inView && document.visibilityState === 'visible' && !still();
      own.element.classList.toggle('is-moving', moving);
      const canvas = $('.scene-lights', own.element);
      if (!moving) { canvas.width = 0; canvas.height = 0; }
      if (!alive || document.visibilityState !== 'visible') return;
      // The hour goes on without animation too, and so do fleets.
      const { night } = daytime.at(own.state.at);
      const between = night > 0 && night < 1;
      own.timer = window.setTimeout(() => show(own), Math.min(own.effectDelay ?? Infinity, own.near ? 1000 : between ? 5000 : 20000));
      if (!moving || !own.points) return;
      const width = Math.min(1280, Math.round($('.scene-stage', own.element).clientWidth * Math.min(2, window.devicePixelRatio || 1)));
      canvas.width = width;
      canvas.height = Math.round(width * 0.375);
      let last = 0;
      const step = (time) => {
        if (!own.element.isConnected) { own.element.classList.remove('is-moving'); return; }
        own.frame = window.requestAnimationFrame(step);
        if (time - last < 1000 / RATE) return;
        last = time;
        paint(own, time);
      };
      own.frame = window.requestAnimationFrame(step);
    }

    function stop(own) {
      own.stops.forEach((end) => end());
      own.stops = [];
      window.cancelAnimationFrame(own.frame);
      window.clearTimeout(own.timer);
      const canvas = $('.scene-lights', own.element);
      canvas.width = 0;
      canvas.height = 0;
    }

    /**
     * Fills the place that `html` made. `state`: `at` is the planet or moon,
     * `kind` says which; `moon` or `parent` is the other one, if it exists;
     * `fleets`, `attacks`, `builds` and `units` are what the page has loaded.
     */
    function start(root, state) {
      const slot = $('[data-homeworld]', root);
      if (!slot) return;
      const key = `${state.kind} ${state.at.id}`;
      const again = scene?.key === key ? scene : null;
      if (scene && !again) stop(scene);
      const own = again || Object.assign(build(state), { key });
      own.state = state;
      scene = own;
      if (slot !== own.element) slot.replaceWith(own.element);
      if (!own.stops.length) {
        own.stops.push(daytime.watch(state.at, () => { if (own.element.isConnected) show(own); }));
        if (window.IntersectionObserver) {
          // Out of sight and back again can come as one report: the last entry counts.
          const observer = new IntersectionObserver((entries) => { own.inView = entries.at(-1).isIntersecting; move(own); });
          observer.observe(own.element);
          own.stops.push(() => observer.disconnect());
        }
        if (window.ResizeObserver) {
          const observer = new ResizeObserver(() => {
            if (!own.element.isConnected) return;
            // A new size is no flight: everything is in its new place at once.
            own.element.classList.add('is-sized');
            arrange(own);
            void own.element.offsetWidth;
            own.element.classList.remove('is-sized');
            move(own);
          });
          observer.observe($('.scene-frame', own.element));
          own.stops.push(() => observer.disconnect());
        }
        if (state.kind === 'planet') {
          const onBattle = ({ detail }) => {
            if (String(detail.id) !== String(own.state.at.id)) return;
            own.state.at = detail;
            if (own.element.isConnected) show(own);
          };
          document.addEventListener('universus:aftermath', onBattle);
          own.stops.push(() => document.removeEventListener('universus:aftermath', onBattle));
        }
        const onSight = () => { if (own.element.isConnected && document.visibilityState === 'visible') show(own); else move(own); };
        document.addEventListener('visibilitychange', onSight);
        own.stops.push(() => document.removeEventListener('visibilitychange', onSight));
        // The player or the device wants more or less movement (UIX-027).
        const onWish = () => move(own);
        document.addEventListener('motionchange', onWish);
        own.stops.push(() => document.removeEventListener('motionchange', onWish));
        if (typeof whenLeft === 'function') whenLeft(root, () => { stop(own); if (scene === own) scene = null; });
      }
      show(own);
    }

    return { html, start, statusClock };
  })();
