  // The simulator can show hundreds of portraits at once. Keep the responsive
  // image and its hashed URL, without the catalogue lighting or firing frames.
  const simulatorImage = (() => {
    const scenes = new Map([
      ['attacker', 'battleship'], ['attackers', 'battleship'],
      ['defender', 'large_shield_dome'], ['defenders', 'large_shield_dome'],
      ['draw', 'weapons_technology'], ['loot', 'large_cargo'],
      ['debris', 'recycler'], ['moon', 'lunar_base'],
      ['weapons', 'weapons_technology'], ['shielding', 'shielding_technology'], ['armour', 'armour_technology']
    ]);
    const premium = new Map([
      ['admiral', 'officer-admiral'], ['engineer', 'officer-engineer'],
      ['protection', 'booster-protection']
    ]);
    return key => {
      const named = scenes.get(key) || key;
      const name = typeof named === 'string' && /^[a-z][a-z0-9_]*$/.test(named) ? named : '';
      const product = premium.get(name);
      const symbol = !name ? 'm-attack' : product ? (name === 'protection' ? 'defences' : `o-${name}`)
        : name === 'lunar_base' ? 'moons' : name.endsWith('_technology') ? `t-${name}` : `u-${name}`;
      const frame = content => `<span class="simulator-image" aria-hidden="true">${content}</span>`;
      if (product && typeof shopArt === 'function') return frame(shopArt(product));
      // Resource icons already include their real artwork with an SVG behind.
      if (['metal', 'crystal', 'deuterium'].includes(name)) return frame(icon(name));
      const portrait = name && typeof art !== 'undefined' ? art.html(name, { size: 64, light: 'day' }) : '';
      const photo = portrait.match(/<img\b[^>]*>/)?.[0] || '';
      return frame(icon(symbol) + photo);
    };
  })();
