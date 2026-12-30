  // Start photographic effects only after the browser has decoded every visible
  // layer. Unmarked frames are inert from their very first style calculation.
  (() => {
    const selector = '.art, .resource-picture, .picture-list li, .page-picture, .scene-picture';
    const attempts = new WeakMap();
    const sheets = new Map();

    // Light strips follow the actual rails and hull plates of the 128px
    // exposures. Keep the photograph, weapon flashes and controls independent.
    const hull = {
      small_cargo: 'M12 56L21 48 48 41 M58 34L100 25 M61 46L103 34',
      large_cargo: 'M8 46L29 40 38 32 108 17 M44 50L113 31',
      light_fighter: 'M19 54L50 40 104 26 M72 42L88 49 103 47',
      heavy_fighter: 'M11 56L28 42 79 25 M60 49L79 42 108 64',
      cruiser: 'M6 54L14 49 74 35 93 34 119 28 M35 54L81 44',
      battleship: 'M6 62L18 59 22 55 54 49 65 43 104 33 M11 68L38 64 70 53 M85 46L100 42',
      colony_ship: 'M10 44L33 41 45 34 87 28 M68 42L94 36 M68 13Q78 -4 88 17',
      recycler: 'M28 66L41 58 51 35 95 25 M58 50L68 45 69 37',
      espionage_probe: 'M25 42L39 35 67 21 91 37 M49 53L64 42 92 41',
      bomber: 'M12 17L45 22 77 19 M61 31L74 28 106 42',
      destroyer: 'M7 39L46 34 52 28 87 21 116 25 M23 55L64 46',
      deathstar: 'M53 52A15 15 0 1 1 83 52A15 15 0 1 1 53 52 M77 10Q91 32 86 64 M90 31L117 33',
      battlecruiser: 'M9 47L68 32 90 23 119 24 M16 54L70 42',
      salvager: 'M30 20L65 14 103 20 M79 29L96 32 M24 36L40 32',
      surveyor: 'M11 46L43 44 61 39 105 36 M49 56L93 50',
      solar_satellite: 'M16 13L72 42 109 33 M36 57L68 45 110 81',
      excavator: 'M50 46L68 27 100 48 119 41 M35 78L87 77'
    };
    const facade = {
      metal_mine: 'M3 32L42 34 91 44 M96 31A14 14 0 0 1 94 57 M6 56L75 82',
      crystal_mine: 'M29 24L76 32 M82 6L108 38 121 37 M83 71L124 68',
      deuterium_synthesizer: 'M2 57L39 47 108 47 M61 13V38 M66 24V40 M86 30V42',
      solar_plant: 'M76 37H89 M82 35V12 M12 60L45 59 92 78',
      fusion_reactor: 'M10 40Q30 -5 66 13 M32 48H74 M76 25Q89 29 92 49',
      robotics_factory: 'M13 57L24 45 43 40 52 66 M59 10L119 7 M63 45L93 46',
      nanite_factory: 'M46 22H82 M51 37H76 M20 62Q68 83 112 62',
      shipyard: 'M11 55L109 45 M19 16L109 9 M17 18V51',
      metal_storage: 'M11 42V12H22V43 M33 46V18H44V47 M63 16L116 11',
      crystal_storage: 'M16 51V27L27 12 55 18 68 33V59 M71 23L95 28 110 42',
      deuterium_tank: 'M21 45L85 34 M31 60L77 54 M108 18Q118 25 116 44',
      research_lab: 'M26 61Q65 -24 102 49 M53 47H107',
      terraformer: 'M52 24H66 M57 30V62 M64 27V61 M17 70L91 79',
      alliance_depot: 'M26 24L79 28 71 37 29 37 M5 69L48 73',
      missile_silo: 'M12 50Q28 78 99 57 M19 42L63 34 110 48',
      space_dock: 'M15 66Q57 -23 104 36 M64 41L117 52',
      lunar_base: 'M11 49Q17 32 34 43 M42 43Q64 14 93 42 M42 48L85 50',
      sensor_phalanx: 'M26 8Q53 44 90 36 M49 42L60 65H33',
      jump_gate: 'M43 57C30 4 91 4 87 56 M23 64L97 62'
    };
    const mines = new Set(['metal_mine', 'crystal_mine', 'deuterium_synthesizer']);

    // Nozzle centres and aft vectors in each 128 x 85 portrait. Ground
    // equipment, satellites and hulls with concealed engines have no jets.
    const drives = {
      small_cargo: [[119,25,-14], [121,34,-14]],
      large_cargo: [[123,17,-12], [125,23,-12], [124,30,-12]],
      light_fighter: [[113,26,-16]],
      heavy_fighter: [[95,11,-21], [121,22,-21]],
      cruiser: [[123,30,-12]],
      battleship: [[125,29,-17], [125,34,-17]],
      colony_ship: [[120,23,-11], [122,29,-11]],
      recycler: [[124,22,-15], [124,32,-15]],
      espionage_probe: [[103,37,-7]],
      bomber: [[74,16,-32], [85,19,-32]],
      destroyer: [[124,27,-7], [124,32,-7]],
      battlecruiser: [[124,27,-14]],
      salvager: [[122,23,-17], [120,32,-17]],
      surveyor: [[118,35,-6], [119,43,-6]]
    };
    function engineTrails(key) {
      const jets = drives[key].map(([x, y, angle]) => {
        const length = Math.min(34, (129 - x) / Math.cos(angle * Math.PI / 180));
        return `<g transform="translate(${x} ${y}) rotate(${angle}) scale(${length / 24} 1)">
          <polygon points="0,-2 7,-1.7 24,0 7,1.7 0,2"/>
          <polygon points="0,-1.3 21,0 0,1.3"/>
          <polygon points="0,-.8 12,0 0,.8"/>
        </g>`;
      }).join('');
      return `<svg viewBox="0 0 128 85" preserveAspectRatio="xMidYMid slice" focusable="false">${jets}</svg>`;
    }

    function paintSkin(frame) {
      const key = frame.dataset.art;
      if (!key && !frame.matches?.('.scene-picture')) return;
      const preview = frame.closest('.skin-preview');
      const { shipSkin, buildingSkin, decoration } = (preview || document.documentElement).dataset;
      const ship = Object.hasOwn(hull, key), building = Object.hasOwn(facade, key);
      let look;
      if ((!key && frame.closest('[data-view="overview"]')) || (preview && decoration)) {
        if (['signal-beacon', 'matrix-decoration'].includes(decoration)) look = decoration;
      } else if (ship && (shipSkin === 'signal-hull' ||
          (shipSkin === 'neon-fleet-trail' && Object.hasOwn(drives, key)) ||
          (['cruiser', 'battleship'].includes(key) && shipSkin === 'matrix-' + key))) look = shipSkin;
      else if (building && (buildingSkin === 'signal-facade' ||
          (mines.has(key) && buildingSkin === 'solar-foundry'))) look = buildingSkin;
      const old = frame.querySelector(':scope > [data-livery]');
      if (old?.dataset.livery === look && (!look || old.dataset.portrait === key)) return;
      old?.remove();
      if (!look) return;
      const layer = document.createElement('span');
      layer.dataset.livery = look;
      if (key) layer.dataset.portrait = key;
      layer.setAttribute('aria-hidden', 'true');
      if (look === 'solar-foundry') {
        frame.append(layer);
        background(layer)?.then(() => {
          if (layer.isConnected) layer.dataset.lit = '';
        }, () => layer.remove());
        return;
      }
      if (look.startsWith('matrix-')) {
        // A looped strip of binary markings behind the illuminated inlay.
        const rain = document.createElement('span');
        rain.className = 'livery-rain';
        const code = ['00110', '0110', '101101', '1010', '1100', '001'];
        for (let i = 0; i < (look === 'matrix-decoration' ? 5 : 19); i++) {
          const trail = document.createElement('span');
          const line = code[i % code.length].repeat(3);
          trail.textContent = line + line;
          rain.append(trail);
        }
        layer.append(rain);
      }
      if (look === 'signal-beacon' || look === 'matrix-decoration') {
        layer.classList.add('livery-monument');
      } else if (look === 'neon-fleet-trail') {
        layer.insertAdjacentHTML('beforeend', engineTrails(key));
      } else {
        const path = ship ? hull[key] : facade[key];
        layer.insertAdjacentHTML('beforeend', `<svg viewBox="0 0 128 ${key === 'excavator' ? 128 : 85}" preserveAspectRatio="none" focusable="false"><path d="${path}"/><path d="${path}"/></svg>`);
      }
      frame.append(layer);
    }

    function background(frame) {
      const hero = frame.matches('.page-picture');
      if (hero && getComputedStyle(frame).display === 'none') return null;
      const style = getComputedStyle(frame, hero ? '::before' : null);
      const url = style.backgroundImage.match(/^url\("([^"]+)"\)$/)?.[1];
      if (!url || new URL(url, location.href).origin !== location.origin) return null;
      // Shop cards share a few sprite sheets. Keep only pending decodes.
      let pending = sheets.get(url);
      if (!pending) {
        const image = new Image();
        image.src = url;
        pending = image.decode().finally(() => sheets.delete(url));
        sheets.set(url, pending);
      }
      return pending;
    }

    async function check(frame) {
      if (!frame.isConnected) return;
      const attempt = {};
      attempts.set(frame, attempt);
      delete frame.dataset.effectsReady;
      const images = [...frame.querySelectorAll('img')];
      const sources = images.map(image => image.currentSrc);
      try {
        if (images.length) {
          // Calling decode too early can fetch lazy images well outside the viewport.
          if (images.some(image => !image.complete || !image.naturalWidth || !image.currentSrc)) return;
          await Promise.all(images.map(image => image.decode()));
          if (images.some((image, i) => !image.complete || !image.naturalWidth ||
            image.currentSrc !== sources[i] || !frame.contains(image))) return;
        } else if (frame.matches('.shop-art, .page-picture')) {
          const loaded = background(frame);
          if (!loaded) return;
          await loaded;
        } else return;
      } catch (_) { return; } // A failed layer or interrupted decode stays still.
      if (attempts.get(frame) !== attempt || !frame.isConnected) return;
      for (const image of images) image.classList.remove('asset-missing');
      frame.dataset.effectsReady = '';
      paintSkin(frame);
    }

    function onImage(event) {
      if (event.target.tagName !== 'IMG') return;
      const frame = event.target.closest(selector);
      if (!frame) return;
      if (event.type === 'error') {
        if (frame.matches('.resource-picture')) event.target.classList.add('asset-missing');
        attempts.delete(frame);
        delete frame.dataset.effectsReady;
      } else check(frame);
    }
    document.addEventListener('load', onImage, true);
    document.addEventListener('error', onImage, true);

    // Recheck cached images inserted by fragments, even when load fired off-DOM.
    // Attribute changes also invalidate a decode still in flight for an old URL.
    new MutationObserver(records => {
      const changed = new Set();
      for (const { target, type, addedNodes, removedNodes, attributeName } of records) {
        if (['data-building-skin', 'data-ship-skin', 'data-decoration'].includes(attributeName)) {
          target.querySelectorAll('.art[data-effects-ready], .scene-picture[data-effects-ready]').forEach(paintSkin);
          continue;
        }
        if (type === 'attributes') {
          const frame = target.closest(selector) || (target.matches('.page-head') && target.querySelector('.page-picture'));
          if (frame) changed.add(frame);
          continue;
        }
        for (const node of addedNodes) {
          if (node.nodeType !== 1) continue;
          if (node.matches(selector)) changed.add(node);
          node.querySelectorAll(selector).forEach(frame => changed.add(frame));
          if (node.matches('img, source') || node.querySelector('img, source')) {
            const frame = target.closest?.(selector);
            if (frame) changed.add(frame);
          }
        }
        for (const node of removedNodes) {
          if (node.matches?.('img, source') || node.querySelector?.('img, source')) {
            const frame = target.closest?.(selector);
            if (frame) changed.add(frame);
          }
        }
      }
      changed.forEach(check);
    }).observe(document.documentElement, {
      subtree: true, childList: true, attributes: true,
      attributeFilter: ['src', 'srcset', 'sizes', 'media', 'data-head', 'data-art', 'data-light', 'data-building-skin', 'data-ship-skin', 'data-decoration']
    });
    document.querySelectorAll(selector).forEach(check);
    window.matchMedia('(min-width: 60rem), (min-resolution: 1.5dppx)').addEventListener('change', () => {
      document.querySelectorAll('.page-picture').forEach(check);
    });
  })();
