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
        'matrix-cruiser', 'space-mate-avatar', 'programmer-socks-avatar'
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
    tiles.set('signal-badge', '<span aria-hidden="true" class="art shop-art first-signal"></span>');
    ['matrix-badge', 'cargo-cult-badge', 'moon-cheese-badge', 'space-pirate-badge', 'galaxy-brain-badge', 'im-rich-badge'].forEach((code, index) => {
      const tile = index + 8;
      tiles.set(code, `<span aria-hidden="true" class="art shop-art shop-pins shop-x${tile % 4} shop-y${Math.floor(tile / 4)}"></span>`);
    });
    ['fleet-pink', 'defense-pink', 'dome-pink', 'fleet-green', 'defense-green', 'dome-green'].forEach((code, index) => {
      tiles.set(code, `<span aria-hidden="true" class="art shop-art shop-beams shop-x${index % 3} shop-y${Math.floor(index / 3)}"></span>`);
    });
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


  /** Choose by Dark Matter quantity, never by comparing different currencies. */
  function topUpPack(offer, missing) {
    if (!(missing > 0) || !offer?.providers?.length) return null;
    const packs = (offer.packs || []).filter(pack => numeric(pack.darkMatter) > 0 && pack.prices?.length)
      .sort((a, b) => numeric(a.darkMatter) - numeric(b.darkMatter));
    return packs.find(pack => numeric(pack.darkMatter) >= missing) ?? packs.at(-1) ?? null;
  }

  function wirePurchasePrice(form, item, regular, balance, cosmetic, offer) {
    const code = form.elements.code;
    const pay = $('[type="submit"]', form);
    const panel = document.createElement('div');
    panel.className = 'dm-shortfall';
    panel.setAttribute('role', 'status');
    $('.form-feedback', form).before(panel);
    const parent = form.closest('dialog');
    // Keep the draft and any validated discount while checkout is on top.
    const heading = $('h2', parent);
    heading.id = 'shop-item-title';
    parent.setAttribute('aria-labelledby', heading.id);
    let price = regular;
    let checked = '';
    let revision = 0;
    async function draw() {
      const turn = ++revision;
      const unchecked = code.value.trim() !== checked;
      const missing = price - balance;
      $('[data-price]', form).innerHTML = `${price < regular ? `<s>${formatNumber(regular)}</s> ` : ''}${darkMatter(price)}`;
      $('[data-balance]', form).innerHTML = darkMatter(balance);
      pay.textContent = t('commerce.purchase.pay', { price: darkMatterText(price) });
      pay.disabled = unchecked || missing > 0;
      panel.hidden = !unchecked && missing <= 0;
      panel.replaceChildren();
      if (unchecked) { panel.textContent = t('commerce.code.try_first'); return; }
      if (missing <= 0) return;
      panel.innerHTML = `<strong>${icon('darkMatter')}${escapeHtml(t('commerce.topup.short', { amount: darkMatterText(missing) }))}</strong>
        <div data-suggestion>${escapeHtml(t('gameplay.loading'))}</div>`;
      const target = $('[data-suggestion]', panel);
      offer ||= captureApi('/api/payments/offer');
      const result = await offer;
      if (turn !== revision || !form.isConnected) return;
      const pack = topUpPack(result.value, missing);
      if (!pack) { target.textContent = t('commerce.buy.unavailable_text'); return; }
      const left = missing - numeric(pack.darkMatter);
      const note = left > 0 ? t('commerce.topup.partial', { amount: darkMatterText(left) })
        : t('commerce.topup.cover', { amount: darkMatterText(-left || 0) });
      target.innerHTML = `<div class="topup-offer">${shopArt(pack.code, 'pack')}<div>
          <b>${escapeHtml(darkMatterText(pack.darkMatter))}</b>
          <span>${escapeHtml(pack.prices.map(money).join(' · '))}</span></div></div>
        <p${left > 0 ? ' class="topup-partial"' : ''}>${escapeHtml(note)}</p>
        ${result.value.providers.every(provider => provider.isTest) ? testMark() : ''}
        <p class="field-hint">${escapeHtml(t('commerce.topup.review'))}</p>
        <button type="button" data-top-up>${escapeHtml(t('commerce.topup.open'))}</button>`;
      $('[data-top-up]', target).addEventListener('click', () => {
        if (turn === revision && code.value.trim() === checked) {
          openCheckout({ ...result.value, supportsGifts: false }, pack, false, { code: item.code, cosmetic });
        }
      });
    }
    code.addEventListener('input', () => { checked = ''; price = regular; feedback(form, ''); draw(); });
    $('[data-try]', form).addEventListener('click', event => withButtonLock(event.currentTarget, async () => {
      const promoCode = code.value.trim();
      feedback(form, '');
      if (!promoCode) { checked = ''; price = regular; return draw(); }
      const turn = ++revision;
      pay.disabled = true;
      try {
        const answer = await send('/api/shop-enhanced/promotions/validate', { promoCode });
        if (revision !== turn || code.value.trim() !== promoCode || !form.isConnected) return;
        const found = codePrice(answer, item.code);
        if (found === null) throw new Error(t('commerce.error.code_not_applicable'));
        price = found;
        checked = promoCode;
        feedback(form, t('commerce.code.works'));
      } catch (error) {
        if (revision !== turn) return;
        checked = ''; price = regular;
        feedback(form, reasonOf(error), true);
      }
      draw();
    }));
    draw();
    return {
      current: () => !pay.disabled && code.value.trim() === checked && balance >= price ? price : null,
      refused(error) {
        if (error.code !== 'insufficient_funds' || error.answer?.balance == null) throw error;
        balance = numeric(error.answer.balance);
        if (error.answer.price != null && checked === code.value.trim()) price = numeric(error.answer.price);
        draw();
        if (price <= balance) throw error;
        return false;
      }
    };
  }

  function resumeShopItem(root, attr) {
    const code = query().get('resume');
    if (!code || root.dataset.resumed === code) return;
    const button = $$('[' + attr + ']', root).find(node => node.getAttribute(attr) === code);
    if (!button || button.disabled || button.getAttribute('aria-disabled') === 'true') return;
    root.dataset.resumed = code;
    button.focus();
    button.click(); // Only reopens the item review, never submits a purchase.
  }

  // The same server limit covers promo checks, purchases and gift codes.
  function codeWarning(policy) {
    if (!policy) return t('commerce.code.caution');
    if (policy.lockedUntil && policy.lockedUntil * 1000 > serverNow()) {
      return t('commerce.code.locked_until', { time: shortOf(policy.lockedUntil) });
    }
    const warning = t('commerce.code.warning', {
      limit: policy.attemptsPerHour, threshold: policy.lockThreshold,
      hours: policy.lockHours, cap: policy.maxLockHours
    });
    return policy.newAccountDays > 0 && policy.lockHours < policy.maxLockHours
      ? warning + ' ' + t('commerce.code.new_account', { days: policy.newAccountDays })
      : warning;
  }
