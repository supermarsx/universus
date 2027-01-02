  // --- Pictures of ships, buildings, defences and research -------------------

  /**
   * Shared portraits use a single WebP per size. Layered art can also
   * combine the subject with local terrain and day or night lighting.
   * Without a picture the line icon stays.
   */
  const art = (() => {
    /** `objects.rs` puts in the digest of the set and what is in it. */
    const [digest, names] = '@objects@'.split('|');
    const entries = (names || '').split(' ').filter(Boolean).map((entry) => entry.split(':'));
    /** `p` portrait, `n` paired portraits, `l` layered, `s` layered in three stages. */
    const forms = new Map(entries.map(([key, form]) => [key, form[0]]));
    /** Behind the form of a sprite stands its width in metres. */
    const widths = new Map(entries.map(([key, form]) => [key, Number(form.slice(1))]));

    /** The ground that suits a planet, by the family of its picture. */
    const GROUNDS = {
      temperate: 'green', ocean: 'green', eyeball: 'green', city: 'green',
      desert: 'desert', sulfur: 'desert',
      rocky: 'rock', carbon: 'rock', clouded: 'rock',
      lava: 'lava',
      ice: 'ice', exotic: 'ice',
      // Nobody can stand on a giant. These are cold places, so ice it is.
      'gas-giant': 'ice', 'ice-giant': 'ice'
    };
    const ON_MOONS = ['lunar_base', 'sensor_phalanx', 'jump_gate'];
    const RESTING = new Map([
      ['gauss_cannon', 'gauss_idle'], ['light_laser', 'laser_idle'],
      ['heavy_laser', 'heavy_idle'], ['ion_cannon', 'ion_idle'], ['plasma_turret', 'plasma_idle']
    ]);

    // Positions use the same 3:2 crop as the ship portraits.
    function shipOverlay(key) {
      let parts;
      if (key === 'recycler') {
        parts = `<path d="M-4 -1 1 -2 4 0 2 2 -3 1Z M-1 0 1 1 2 0Z" fill-rule="evenodd"/>
          <path d="M-3 -2 2 -2 3 1 -1 2 -2 0Z"/>
          <path d="M-3 -1 3 -1 3 0 0 0 0 2 -2 1Z"/>
          <path d="M-2 -2 2 -1 1 1 -1 2Z"/>
          <path d="M-1 -3 1 -3 1 2 -1 3Z"/>`;
      } else if (key === 'bomber') {
        // Local coordinates point down the casing. Draw the far side first.
        parts = `<g>
          <g class="charge-jet">
            <path d="M-.9 -4 Q-1 -8 0 -16 Q1 -8 .9 -4Z"/>
            <path d="M-.46 -4 0 -10 .46 -4Z"/>
          </g>
          <path class="charge-tail" d="M-1 -1 -2.35 -4.7 -1.35 -4.4 0 -2 1.4 -4.4 2.25 -4.4 1 -1Z"/>
          <path class="charge-shell" d="M-.75 -4.5H.75L1.48 -2.5V1.6Q1.44 3.8 0 4.65Q-1.6 3.7 -1.6 1.6V-2.5Z"/>
          <path class="charge-rim" d="M-.75 -4.35 -.2 -4.4 -.52 -2.45 -.55 1.9Q-.55 3.5 0 4.45Q-1.22 3.4 -1.22 1.6V-2.4Z"/>
          <path class="charge-bands" d="M-1.5 -2.1Q0 -1.6 1.4 -2 M-1.5 1Q0 1.5 1.4 1"/>
          <path class="charge-fuse" d="M-1.3 2.4Q0 2.95 1.21 2.4M-.7 -4.45H.7"/>
        </g>`.repeat(3);
      } else return '';
      return `<svg class="ship-particles" aria-hidden="true" focusable="false" viewBox="0 0 128 85" preserveAspectRatio="xMidYMid slice">${parts}</svg>`;
    }

    function groundOf(key, place) {
      if (key === 'space_dock') return 'ground_orbit';
      if (ON_MOONS.includes(key) || place?.isMoon) return 'ground_moon';
      return `ground_${GROUNDS[place?.planetType] || 'rock'}`;
    }
    /** Three steps are enough to see that something grew. */
    const stageOf = (level) => (numeric(level) >= 15 ? 3 : numeric(level) >= 5 ? 2 : 1);

    /** The address of a sprite such as `layer-cruiser-night`, or '' if there is none. `sharp` 2 has twice the pixels. */
    function url(name, sharp = 1) {
      const known = forms.has(name) || forms.get(name.replace(/-(day|night)$/, '')) === 'l';
      return known && digest ? `/static/object-${name}${sharp > 1 ? '-2x' : ''}.${digest}.webp` : '';
    }
    /** Metres from edge to edge of the whole sprite, or 0 if there is none. */
    const metres = (key) => widths.get(`layer-${key}`) || widths.get(`layer-${key}-day`) || 0;
    const file = (name, size) => `/static/object-${name}-${size}.${digest}.webp`;

    /** Match the resource icons in the server-rendered top bar. */
    function resourceUrl(name) {
      const key = name === 'darkMatter' ? 'dark_matter' : name;
      return ['metal', 'crystal', 'deuterium', 'energy', 'dark_matter'].includes(key) && forms.has(key) && digest
        ? file(key, 128) : '';
    }

    /** The browser takes the smallest that is sharp on its screen. */
    const sources = (name) => [128, 256, 512].map((width) => `${file(name, width)} ${width}w`).join(', ');
    const fallback = (name, size) => file(name, size <= 64 ? 128 : 256);
    const image = (name, size, lazy) => `<img src="${fallback(name, size)}" srcset="${sources(name)}" sizes="${size}px" alt="" width="${size}" height="${size}"${lazy ? ' loading="lazy"' : ''} decoding="async" data-picture>`;
    const variant = (key, light) => light === 'night' ? `${key}_night` : key;
    let currentLight = 'day';

    /** The browser retains the previous bitmap while loading the next one.
     * Change the responsive candidates first, without disturbing lazy loading. */
    function illuminate({ part, night }) {
      const next = night > .5 || (night === .5 && part === 'dusk') ? 'night' : 'day';
      const warm = (part === 'dusk' && next === 'day') || (part === 'dawn' && next === 'night');
      if (next === currentLight && !warm) return;
      currentLight = next;
      for (const frame of document.querySelectorAll('.art[data-portrait-light]')) {
        const key = frame.dataset.art;
        const img = frame.querySelector('img');
        if (!img || forms.get(key) !== 'n') continue;
        if (frame.dataset.portraitLight !== next) {
          const name = variant(key, next);
          delete frame.dataset.effectsReady;
          frame.dataset.portraitLight = next;
          img.classList.remove('asset-missing');
          img.srcset = sources(name);
          img.src = fallback(name, Number(img.getAttribute('width')));
        }
        // During twilight warm only the visible, already loaded portraits at
        // the size this screen needs. Offscreen cards stay lazy.
        if (!warm || document.hidden || navigator.connection?.saveData || !img.naturalWidth) continue;
        const box = img.getBoundingClientRect();
        if (box.bottom <= 0 || box.top >= window.innerHeight || !box.width) continue;
        const preload = new Image();
        preload.fetchPriority = 'low';
        preload.sizes = img.sizes;
        preload.srcset = sources(variant(key, next === 'day' ? 'night' : 'day'));
      }
    }

    /**
     * The picture of a thing at `size` pixels, or '' if there is none. Up to 48
     * pixels there never is one: there the icon has a design of its own, on
     * sharp screens as well. It always stands beside the name, so it says
     * nothing to a screen reader. The same input gives the same text: a page may
     * compare it.
     */
    function html(key, { size = 88, level = 0, place = null, light = forms.get(key) === 'n' ? currentLight : 'day', lazy = true, catalogue = false, destination = null } = {}) {
      const form = forms.get(key);
      if (!form || !digest || size <= 48) return '';
      if (form === 'p' || form === 'n') {
        const idle = RESTING.get(key);
        const paired = form === 'n';
        // Draw the isolated weapon light over the firing exposure, below its
        // resting frame. The dome's thin rim stays visible between impacts.
        const emission = idle || key === 'small_shield_dome' || key === 'large_shield_dome'
          ? '<span aria-hidden="true" class="emission"></span>' : '';
        const timing = paired ? ` data-portrait-light="${light === 'night' ? 'night' : 'day'}"` : '';
        return `<span class="art" data-art="${key}"${timing}${catalogue ? ' data-catalogue' : ''}>${image(paired ? variant(key, light) : key, size, lazy)}${emission}${shipOverlay(key)}${catalogue ? '<span class="wait-ways" data-storage-way hidden></span>' : ''}${destination ? `<a class="facility-link" href="${escapeHtml(destination.href)}" aria-label="${escapeHtml(destination.label)}" title="${escapeHtml(destination.label)}"><span aria-hidden="true">&#8599;</span></a>` : ''}${idle && forms.has(idle) ? `<span class="rest-frame">${image(idle, size, lazy)}</span>` : ''}</span>`;
      }
      const name = form === 's' ? `${key}-${stageOf(level)}-${light}` : `${key}-${light}`;
      return `<span class="art art-ground">${image(`${groundOf(key, place)}-${light}`, size, lazy)}${image(name, size, lazy)}</span>`;
    }

    return { url, metres, html, illuminate, resourceUrl, has: (key) => forms.has(key), stageOf, groundOf };
  })();

