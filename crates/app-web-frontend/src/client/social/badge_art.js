  // Row-major positions on the two four-by-four sheets. Never infer a hidden goal.
  const goalPictures = [
    'first_fleet', 'fleet_commander', 'fleet_admiral', 'first_colony',
    'star_empire', 'moonrise', 'pathfinder', 'deep_space_veteran',
    'secret_expedition', 'eyes_in_the_dark', 'spymaster', 'million_metal',
    'crystal_cutter', 'deuterium_refiner', 'metal_empire', 'foundations',
    'architect', 'megastructure', 'apprentice', 'scholar',
    'shipwright', 'arsenal', 'first_trade', 'merchant',
    'first_victory', 'iron_wall', 'battle_hardened', 'conqueror',
    'alliance_member', 'first_war_won', 'alliance_diplomat', 'season_podium'
  ];
  function goalPicture(item) {
    const icon = goalPictures.includes(item.art) ? item.art : /^career_(.+)_[1-8]$/.exec(item.code)?.[1] || item.code;
    const index = goalPictures.indexOf(icon);
    if (!item.code) return '<span class="goal-picture goal-locked" aria-hidden="true"></span>';
    if (index < 0) return '<span class="goal-picture sheet-b col-3 row-3" aria-hidden="true"></span>';
    return `<span aria-hidden="true" class="goal-picture sheet-${index < 16 ? 'a' : 'b'} col-${index % 4} row-${Math.floor(index / 4) % 4}"></span>`;
  }

  // Some award codes predate the achievement that grants them.
  function badgePicture(badge) {
    if (badge.code?.endsWith('-badge') && typeof shopArt === 'function') {
      const pin = shopArt(badge.code, 'cosmetic');
      if (pin.includes('shop-pins')) return pin.replace('shop-art ', 'shop-art goal-picture ');
    }
    const source = {
      cadet: 'first_fleet', admiral: 'fleet_admiral', industrialist: 'million_metal',
      magnate: 'metal_empire', pioneer: 'star_empire', moonwalker: 'moonrise',
      voyager: 'secret_expedition', warlord: 'battle_hardened', guardian: 'iron_wall',
      diplomat: 'alliance_diplomat', laureate: 'season_podium'
    };
    return goalPicture({ code: source[badge.code] || badge.code });
  }

  function badgeToken(picture, name, about) {
    return `<button type="button" class="tip-word profile-award"${tipCard({ title: name, text: about })}>${picture}<span>${escapeHtml(name)}</span></button>`;
  }
