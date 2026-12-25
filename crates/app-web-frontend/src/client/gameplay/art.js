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
    /** Key to form: `p` one picture, `l` day and night, `s` the same in three stages. */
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
    const image = (name, size, lazy) => `<img src="${file(name, size <= 64 ? 128 : 256)}" srcset="${[128, 256, 512].map((width) => `${file(name, width)} ${width}w`).join(', ')}" sizes="${size}px" alt="" width="${size}" height="${size}"${lazy ? ' loading="lazy"' : ''} decoding="async" data-picture>`;

    /**
     * The picture of a thing at `size` pixels, or '' if there is none. Up to 48
     * pixels there never is one: there the icon has a design of its own, on
     * sharp screens as well. It always stands beside the name, so it says
     * nothing to a screen reader. The same input gives the same text: a page may
     * compare it.
     */
    function html(key, { size = 88, level = 0, place = null, light = 'day', lazy = true, catalogue = false } = {}) {
      const form = forms.get(key);
      if (!form || !digest || size <= 48) return '';
      if (form === 'p') return `<span class="art" data-art="${key}"${catalogue ? ' data-catalogue' : ''}>${image(key, size, lazy)}</span>`;
      const name = form === 's' ? `${key}-${stageOf(level)}-${light}` : `${key}-${light}`;
      return `<span class="art art-ground">${image(`${groundOf(key, place)}-${light}`, size, lazy)}${image(name, size, lazy)}</span>`;
    }

    return { url, metres, html, resourceUrl, has: (key) => forms.has(key), stageOf, groundOf };
  })();

