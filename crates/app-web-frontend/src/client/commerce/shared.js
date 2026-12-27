  // --- Shop: names and prices -----------------------------------------------------------

  const premiumKey = (code) => String(code).replaceAll('-', '_');
  // Four columns per sheet. Codes stay fixed even when the shop is filtered,
  // translated, reordered or a product is no longer sold.
  const shopArt = (() => {
    const sheets = {
      premium: [
        'booster-production-bronze', 'booster-production-silver', 'booster-production-gold', 'booster-research',
        'booster-research-elite', 'booster-building', 'booster-fleet-speed', 'booster-protection',
        'officer-commander', 'officer-admiral', 'officer-engineer', 'officer-geologist',
        'officer-technocrat', 'pack-starter', 'pack-advanced', 'pack-elite'
      ],
      matrix: [
        'comet-avatar', 'matrix-badge', 'neon-fleet-trail', 'matrix-cruiser',
        'matrix-battleship', 'solar-foundry', 'matrix-decoration', 'matrix-complete',
        'signal-badge', 'signal-avatar', 'signal-beacon', 'signal-hull',
        'signal-facade', 'architect-avatar', 'architect-theme', ':matrix'
      ],
      avatars: [
        'redditor-avatar', 'doomer-avatar', 'veteran-avatar', 'starfan-avatar',
        'matrixfan-avatar', 'fortress-avatar', 'fedora-avatar', 'troll-avatar',
        'memester-avatar', 'catpilot-avatar', 'voidwhale-avatar', 'solaris-avatar',
        'archivist-avatar', 'spore-avatar', 'eclipse-avatar'
      ],
      legends: [
        'blackhole-avatar', 'fighter-avatar', 'ocean-avatar', 'commander-avatar',
        'uwu-avatar', 'lonely-avatar', 'boss-avatar', 'fans-avatar',
        'santa-avatar', 'mother-avatar', 'father-avatar', 'newyear-avatar',
        'matrix-cruiser'
      ],
      matter: [
        'ad-free', 'dm-500', 'dm-2500', 'dm-6500',
        'dm-15000', ':pack', ':booster', ':officer',
        ':resource_pack', ':gift', ':code', ':cosmetic'
      ]
    };
    const tiles = new Map();
    for (const [sheet, codes] of Object.entries(sheets)) {
      codes.forEach((code, index) => tiles.set(code,
        `<span aria-hidden="true" class="art shop-art shop-${sheet} shop-x${index % 4} shop-y${Math.floor(index / 4)}"></span>`));
    }
    // Each theme pair shares one photograph in the three-column contact sheet.
    ['spring', 'summer', 'autumn', 'winter', 'oled', 'terminal', 'underground', 'heroes', 'pop'].forEach((family, index) => {
      const photo = `<span aria-hidden="true" class="art shop-art shop-themes shop-x${index % 3} shop-y${Math.floor(index / 3)}"></span>`;
      tiles.set(family + '-dark', photo);
      tiles.set(family + '-light', photo);
    });
    return (code, category = 'booster') => tiles.get(code) || tiles.get(`:${category}`) || tiles.get(':booster');
  })();

  const shopLine = (picture, content) => `<span class="shop-line">${picture}<span>${content}</span></span>`;
  const premiumName = (item) => named(`commerce.item.${premiumKey(item.code)}`, item.code);
  const cosmeticName = (item) => named(`commerce.cosmetic.${premiumKey(item.code)}.name`, item.name ?? item.code);
  const cosmeticAbout = (item) => (texts[`commerce.cosmetic.${premiumKey(item.code)}.about`] ? t(`commerce.cosmetic.${premiumKey(item.code)}.about`) : item.description ?? '');
  const effectName = (effect) => named(`commerce.effect.${effect}`, effect);
  const rarityChip = (rarity) => `<span class="rarity is-${escapeHtml(rarity)}">${escapeHtml(named(`commerce.rarity.${rarity}`, rarity))}</span>`;

  /** What an item does, from the numbers of the server. */
  function effectLines(effects) {
    return Object.entries(effects || {}).map(([effect, amount]) => {
      const key = `commerce.effect_line.${effect}`;
      return texts[key] ? t(key, { amount: numeric(amount), count: numeric(amount) }) : t('commerce.effect_other', { name: effectName(effect), amount: numeric(amount) });
    });
  }

  /** Money as the player's language writes it. `amount` is the decimal text of the server. */
  function money({ currency, amount }) {
    return new Intl.NumberFormat(language, { style: 'currency', currency }).format(Number(amount));
  }
  const darkMatter = (amount) => `<span class="amount resource-darkMatter">${icon('darkMatter')}<span class="sr-only">${escapeHtml(t('shell.resource.dark_matter'))}</span>${formatNumber(amount)}</span>`;
  /** The amount with its picture and its name. */
  const darkMatterNamed = (amount) => `<span class="amount resource-darkMatter">${icon('darkMatter')}${escapeHtml(darkMatterText(amount))}</span>`;
  const darkMatterText = (amount) => t('commerce.dark_matter', { count: numeric(amount) });

  /** Terms of a sale as they are: the regular price, when it ends, how many are left. */
  function saleNote({ regular = '', endsAt = null, stockLeft = null }) {
    const notes = [
      regular && `<s>${regular}</s>`,
      isMoment(endsAt) && `${escapeHtml(t('commerce.sale.until'))} ${momentOf(endsAt)}`,
      stockLeft !== null && stockLeft !== undefined && escapeHtml(t('commerce.sale.left', { count: numeric(stockLeft) }))
    ].filter(Boolean);
    return notes.length ? `<p class="sale-note"><span class="status-chip">${escapeHtml(t('commerce.sale.title'))}</span> ${notes.join(' · ')}</p>` : '';
  }

  const providerName = (provider) => named(`commerce.provider.${provider}`, provider);

  /** Regions of `Intl` that are no country with an address today. */
  const NO_COUNTRY = ['AC', 'AN', 'BU', 'CP', 'CQ', 'CS', 'DD', 'DG', 'DY', 'EA', 'EU', 'EZ', 'FX', 'HV', 'IC', 'NH', 'NT', 'QO', 'RH', 'SU', 'TA', 'TP', 'UK', 'UN', 'VD', 'XA', 'XB', 'YD', 'YU', 'ZR', 'ZZ'];
  /** `[code, name]` of the countries that are served, by name. */
  function countries(allowed) {
    const names = new Intl.DisplayNames(language, { type: 'region', fallback: 'none' });
    const letters = Array.from({ length: 26 }, (_, index) => String.fromCharCode(65 + index));
    const codes = allowed || letters.flatMap((first) => letters.map((second) => first + second)).filter((code) => !NO_COUNTRY.includes(code));
    return codes.map((code) => [code, names.of(code)]).filter(([, name]) => name).sort((a, b) => a[1].localeCompare(b[1], language));
  }

