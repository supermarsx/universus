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

  // Medal photographs are separate from the achievement illustrations.
  const medalCodes = [
    'cadet', 'admiral', 'industrialist', 'magnate',
    'architect', 'scholar', 'merchant', 'pioneer',
    'moonwalker', 'voyager', 'spymaster', 'warlord',
    'guardian', 'conqueror', 'diplomat', 'laureate',
    'career_pathfinder_4', 'career_eyes_in_the_dark_4', 'career_battle_hardened_4',
    'career_first_war_won_4', 'career_arsenal_4', 'career_metal_empire_4'
  ];
  function badgePicture(badge) {
    if (badge.code === 'signal-badge') return '<span aria-hidden="true" class="goal-picture first-signal"></span>';
    if (badge.code?.endsWith('-badge') && typeof shopArt === 'function') {
      const pin = shopArt(badge.code, 'cosmetic');
      if (pin.includes('shop-pins')) return pin.replace('shop-art ', 'shop-art goal-picture ');
    }
    const index = medalCodes.indexOf(badge.code);
    if (index < 0) return goalPicture(badge);
    return `<span aria-hidden="true" class="goal-picture ${index < 16 ? 'service-pin' : 'career-pin'} col-${index % 4} row-${Math.floor((index % 16) / 4)}"></span>`;
  }

  function badgeToken(picture, name, about) {
    return `<button type="button" class="tip-word profile-award"${tipCard({ title: name, text: about })}>${picture}<span>${escapeHtml(name)}</span></button>`;
  }
