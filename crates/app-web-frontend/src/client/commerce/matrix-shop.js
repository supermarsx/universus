  // --- Cosmetics, codes, sales and the Matrix ----------------------------------------------

  const LIGHT_EFFECTS = new Set(['fleet_beam', 'defense_beam', 'dome_shield']);
  const COSMETIC_KINDS = ['ship_skin', 'building_skin', 'avatar', 'badge', 'theme', 'decoration', ...LIGHT_EFFECTS];
  const COSMETIC_ICONS = { ship_skin: 'fleet', building_skin: 'buildings', avatar: 'account', badge: 'star', theme: 'matrix', decoration: 'planet', fleet_beam: 'fleet', defense_beam: 'defences', dome_shield: 'l-shield' };
  const cosmeticKind = (kind) => named(`commerce.kind.${kind}`, kind);

  function categoryPicker(items, name) {
    const kinds = COSMETIC_KINDS.filter((kind) => items.some((item) => item.kind === kind));
    if (kinds.length < 2) return '';
    const buttons = ['all', ...kinds].map(kind => {
      const count = kind === 'all' ? items.length : items.filter(item => item.kind === kind).length;
      const label = kind === 'all' ? t('commerce.kind.all') : cosmeticKind(kind);
      return `<button type="button" class="matrix-filter" data-kind="${kind}" aria-pressed="false">
        <span class="matrix-filter-name">${escapeHtml(label)}</span>
        <span class="matrix-filter-count">${formatNumber(count)}</span></button>`;
    });
    return `<div class="matrix-filters"><div class="category-picker" role="group" aria-label="${escapeHtml(t('commerce.tab.' + name))}">${buttons.join('')}</div></div>`;
  }

  function wireCategories(root, name, items) {
    const panel = $('#panel-' + name, root);
    const buttons = $$('[data-kind]', panel);
    if (!buttons.length) return;
    const field = name === 'mine' ? 'collection' : 'kind';
    const kinds = new Map(items.map((item) => [item.code, item.kind]));
    const show = (choice) => {
      buttons.forEach((button) => button.setAttribute('aria-pressed', String(button.dataset.kind === choice)));
      $$('[data-category], [data-card]', panel).forEach((item) => {
        item.hidden = choice !== 'all' && (item.dataset.category || kinds.get(item.dataset.card)) !== choice;
      });
    };
    const initial = query().get(field);
    show(buttons.some((button) => button.dataset.kind === initial) ? initial : 'all');
    buttons.forEach((button) => button.addEventListener('click', () => {
      show(button.dataset.kind);
      const url = playerPaths.expand();
      if (button.dataset.kind === 'all') url.searchParams.delete(field);
      else url.searchParams.set(field, button.dataset.kind);
      window.history.replaceState(window.history.state, '', url);
    }));
  }

  function wearControl(item) {
    const action = LIGHT_EFFECTS.has(item.kind)
      ? t(item.worn ? 'commerce.light.remove' : 'commerce.light.equip')
      : t(item.worn ? 'commerce.wear.take_off' : 'commerce.wear.use');
    const attr = item.worn ? `data-off="${escapeHtml(item.kind)}"` : `data-wear="${escapeHtml(item.code)}"`;
    const label = escapeHtml(`${action} · ${cosmeticName(item)}`);
    const button = `<button type="button" class="secondary compact-button" ${attr} aria-label="${label}">${escapeHtml(action)}</button>`;
    return item.worn ? `<span class="button-row">${statusChip(t('commerce.wear.on'), 'good')}${button}</span>` : button;
  }

  async function wearCosmetic(item) {
    await send('/api/shop-enhanced/my-cosmetics/wear', { cosmetic: item.code });
    if (item.kind === 'avatar') shell.setAvatar(item.code);
    if (item.kind === 'theme') refreshLook();
    if (LIGHT_EFFECTS.has(item.kind) || ['ship_skin', 'building_skin', 'decoration'].includes(item.kind)) shell.setCombatStyle(item.kind, item.code);
    return t('commerce.wear.done');
  }

  function wireWearControls(root, items, reload) {
    wireDeeds(root, '[data-wear]', ({ dataset }) => wearCosmetic(items.find(item => item.code === dataset.wear)), reload);
    wireDeeds(root, '[data-off]', async ({ dataset }) => {
      await send('/api/shop-enhanced/my-cosmetics/take-off', { kind: dataset.off });
      if (dataset.off === 'avatar') shell.setAvatar(null);
      if (dataset.off === 'theme') refreshLook();
      if (LIGHT_EFFECTS.has(dataset.off) || ['ship_skin', 'building_skin', 'decoration'].includes(dataset.off)) shell.setCombatStyle(dataset.off, null);
      return t('commerce.wear.taken_off');
    }, reload);
  }

  async function offerWear(item, reload) {
    const yes = await confirmAction({
      title: t('commerce.purchase.done', { name: cosmeticName(item) }),
      text: t(LIGHT_EFFECTS.has(item.kind) ? 'commerce.light.now' : 'shell.matrix.wear_now', { kind: cosmeticKind(item.kind) }),
      confirm: t(LIGHT_EFFECTS.has(item.kind) ? 'commerce.light.equip' : 'commerce.wear.use')
    });
    if (!yes) return reload();
    try {
      const text = await wearCosmetic(item);
      notify({ tone: 'good', id: 'order', text });
    } catch (error) { tellRefusal(error); }
    reload();
  }

  function collectionRow(item) {
    const picture = shopArt(item.code, 'cosmetic');
    const name = escapeHtml(cosmeticName(item));
    const details = `${rarityChip(item.rarity)}${cosmeticStock(item)}<small>${momentOf(item.obtainedAt)}</small>`;
    if (item.kind === 'avatar') {
      return `<li class="picture-choice${item.worn ? ' is-worn' : ''}">
        <button type="button" class="thing-link" data-thing="p-${escapeHtml(item.code)}" aria-haspopup="dialog">${picture}<strong>${name}</strong></button>
        <span class="order-about" hidden>${escapeHtml(cosmeticAbout(item))}</span>${details}${wearControl(item)}</li>`;
    }
    const effect = LIGHT_EFFECTS.has(item.kind) ? `<small>${escapeHtml(cosmeticAbout(item))}</small>` : '';
    return `<li><span class="shop-line">${picture}<span>
      <button type="button" class="thing-link" data-thing="p-${escapeHtml(item.code)}" aria-haspopup="dialog"><strong>${name}</strong></button>
      <span class="order-about" hidden>${escapeHtml(cosmeticAbout(item))}</span> ${details}${effect}</span></span>${wearControl(item)}</li>`;
  }

  const matrixSorts = () => ({
    level: t('shell.matrix.level'), category: t('shell.matrix.category'),
    low: t('shell.matrix.low'), high: t('shell.matrix.high'), name: t('shell.matrix.name')
  });

  function sortedCosmetics(items, sort) {
    const price = item => numeric(item.sale?.price ?? item.price);
    const byCost = (a, b) => price(a) - price(b);
    const compare = (a, b) => {
      if (sort === 'name') return cosmeticName(a).localeCompare(cosmeticName(b), language);
      if (sort === 'category') return COSMETIC_KINDS.indexOf(a.kind) - COSMETIC_KINDS.indexOf(b.kind);
      if (sort === 'low') return byCost(a, b);
      if (sort === 'high') return byCost(b, a);
      return numeric(a.matrixLevel) - numeric(b.matrixLevel) || byCost(a, b);
    };
    return [...items].sort(compare);
  }

  function wireMatrixSort(root, items) {
    const select = $('[data-matrix-sort]', root);
    select.addEventListener('change', () => {
      const grid = $('[data-matrix-grid]', root);
      const cards = new Map($$('[data-card]', grid).map(card => [card.dataset.card, card]));
      for (const item of sortedCosmetics(items, select.value)) grid.append(cards.get(item.code));
      const url = playerPaths.expand();
      if (select.value === 'level') url.searchParams.delete('sort');
      else url.searchParams.set('sort', select.value);
      window.history.replaceState(window.history.state, '', url);
    });
  }

  function cosmeticStock(item) {
    if (!Number.isInteger(item.stockRemaining)) return '';
    const left = Math.max(0, item.stockRemaining);
    const count = t('commerce.limited', { left, total: numeric(item.stockLimit) });
    const label = left ? count : t('commerce.sold_out') + ' · ' + count;
    return `<span data-stock-left="${left}">${statusChip(label, left ? 'warn' : 'bad')}</span>`;
  }

  function cosmeticCard(item, wornCode = null) {
    const soldOut = Number.isInteger(item.stockRemaining) && item.stockRemaining <= 0;
    const stock = soldOut && !item.owned ? '' : cosmeticStock(item);
    const isLocked = !item.owned && !item.unlocked;
    const sale = item.sale;
    const price = item.price === null || item.price === undefined ? '' : `<p class="item-price premium-price"><span>${escapeHtml(t('commerce.price'))}</span>${darkMatterNamed(sale?.price ?? item.price)}</p>`;
    const symbol = COSMETIC_ICONS[item.kind] || 'star';
    const target = item.target ? ` · ${escapeHtml(item.kind === 'building_skin' ? buildingName(item.target) : unitName(item.target))}` : '';
    const deal = sale && !item.owned ? saleNote({ regular: sale.regularPrice ? darkMatterText(sale.regularPrice) : '', endsAt: sale.endsAt ?? sale.saleEndsAt, stockLeft: sale.stockLeft }) : '';
    const requirement = !item.matrixLevel || item.owned || soldOut ? '' : isLocked
      ? `<p class="order-reason">${icon('lock')}<span>${escapeHtml(t('commerce.needs_level', { level: numeric(item.matrixLevel) }))}</span></p>`
      : statusChip(matrixLevel(item.matrixLevel), 'good');
    const kind = `<span class="cosmetic-kind">${icon(symbol)}${escapeHtml(cosmeticKind(item.kind))}${target}</span>`;
    const wearable = ['avatar', 'ship_skin', 'building_skin', 'decoration'].includes(item.kind) || LIGHT_EFFECTS.has(item.kind);
    const worn = item.code === wornCode;
    const ownership = item.owned && wearable && !worn ? statusChip(t('commerce.owned'), 'good') : '';
    let action = '';
    if (item.owned) {
      action = wearable ? wearControl({ ...item, worn }) : statusChip(t('commerce.owned'), 'good');
    } else if (soldOut) {
      action = cosmeticStock(item);
    } else if (isLocked && item.matrixLevel) {
      action = `<a class="button secondary" href="/matrix-shop?tab=matrix">${escapeHtml(t('commerce.matrix.sources'))}</a>`;
    } else if (price && !isLocked) {
      action = `<button type="button" data-cosmetic="${escapeHtml(item.code)}" aria-label="${escapeHtml(t('commerce.get_named', { name: cosmeticName(item) }))}">${escapeHtml(t('commerce.get'))}</button>`;
    }
    if (item.kind === 'theme' && previewPalettes(item.code)) {
      action = `<div class="matrix-theme-actions"><button type="button" class="secondary" data-theme-preview aria-haspopup="dialog"
        aria-label="${escapeHtml(t('commerce.theme.preview') + ' · ' + cosmeticName(item))}">${escapeHtml(t('commerce.theme.preview'))}</button>${action}</div>`;
    }
    const traits = stock + requirement + ownership;
    return orderCard({
      symbol, thing: '', portrait: shopArt(item.code, 'cosmetic'), title: cosmeticName(item), about: cosmeticAbout(item),
      key: item.code, locked: isLocked, badge: kind + rarityChip(item.rarity),
      body: `<div class="shop-specs">${traits ? `<div class="shop-traits">${traits}</div>` : ''}
        ${item.code === 'neon-fleet-trail' ? '<progress class="neon-preview" aria-hidden="true" value="74" max="100"></progress>' : ''}
        ${item.owned || soldOut ? '' : deal + price}</div>`,
      action
    });
  }

  const rewardArt = (reward) => reward ? shopArt(reward.code, reward.type === 'cosmetic' ? 'cosmetic' : reward.currency ? 'pack' : 'booster') : shopArt(':matrix');
  // Public promotions supply a code, while Matrix levels supply a typed reward.
  const promoReward = (promotion) => typeof promotion.reward === 'string'
    ? { code: promotion.reward, type: promotion.kind } : promotion.reward;
  const rewardName = (reward) => (reward ? (reward.type === 'cosmetic' ? cosmeticName(reward) : premiumName(reward)) : t('commerce.matrix.no_reward'));
  const discountText = (promotion) => (promotion.percent ? t('commerce.promo.percent', { percent: numeric(promotion.percent) }) : promotion.amount ? (promotion.currency ? t('commerce.promo.amount', { amount: priceText(promotion, promotion.amount) }) : t('commerce.promo.amount', { amount: darkMatterText(promotion.amount) })) : promotion.reward ? rewardName(promoReward(promotion)) : '');

  async function loadMatrixShop(root) {
    const reload = () => loadMatrixShop(root);
    root._stopMatrixMotion?.();
    loading(root, t('gameplay.loading'));
    const at = '/api/shop-enhanced';
    try {
      const [cosmetics, mine, promotions, sales, progress, account, policy] = await Promise.all([
        api(`${at}/cosmetics`), api(`${at}/my-cosmetics`), api(`${at}/promotions`), api(`${at}/flash-sales`), api(`${at}/matrix/progress`, { fresh: true }), api('/api/account/resources'), captureApi('/api/shop')
      ]);
      const claimable = progress.levels.filter((level) => level.reached && !level.claimed && level.reward).length;
      const tabs = [['cosmetics', t('commerce.tab.cosmetics')], ['mine', t('commerce.tab.mine'), mine.length], ['matrix', t('commerce.tab.matrix'), claimable], ['codes', t('commerce.tab.codes')]];
      const chosen = wantedTab(root, tabs);
      const keys = root._matrixKeys ||= { buy: orderKeys(), redeem: orderKeys() };
      pageHead.fill({ facts: [['darkMatter', t('commerce.balance'), formatNumber(account.darkMatter)], ['shop', t('commerce.tab.mine'), formatNumber(mine.length)]] });
      const sorts = matrixSorts();
      const order = Object.hasOwn(sorts, query().get('sort')) ? query().get('sort') : 'level';
      const sortControl = `<div class="matrix-sort"><label for="matrix-sort">${escapeHtml(t('shell.matrix.sort'))}</label>
        <select id="matrix-sort" data-matrix-sort>${Object.entries(sorts).map(([key, label]) => `<option value="${key}"${key === order ? ' selected' : ''}>${escapeHtml(label)}</option>`).join('')}</select>
        ${statusChip(matrixLevel(progress.level), 'good')}</div>`;
      const worn = new Map(mine.filter(item => item.worn).map(item => [item.kind, item.code]));
      const wornKinds = COSMETIC_KINDS.filter((kind) => mine.some((item) => item.kind === kind));
      root.innerHTML = `${purchaseNotice(policy.value)}${tabStrip(t('page.matrix-shop'), tabs, chosen)}
        ${tabPanel('cosmetics', chosen, `<section class="panel balance-head"><div><p class="field-hint">${escapeHtml(t('commerce.balance'))}</p><p class="big-number">${darkMatter(account.darkMatter)}</p></div><p>${escapeHtml(t('commerce.cosmetics_text'))}</p></section><section class="order-section"><h2 class="sr-only">${escapeHtml(t('commerce.tab.cosmetics'))}</h2>${categoryPicker(cosmetics, 'cosmetics')}${sortControl}<ul class="order-grid" data-matrix-grid>${sortedCosmetics(cosmetics, order).map(item => cosmeticCard(item, worn.get(item.kind))).join('')}</ul></section>`)}
        ${tabPanel('mine', chosen, `<section class="panel">${panelHead(t('commerce.tab.mine'), mine.length)}<p>${escapeHtml(t('commerce.wear.text'))}</p>${categoryPicker(mine, 'mine')}${mine.length ? wornKinds.map((kind) => `<div data-category="${kind}"><h3>${escapeHtml(cosmeticKind(kind))}</h3><ul class="${kind === 'avatar' ? 'picture-choices' : 'plain-list'}">${mine.filter((item) => item.kind === kind).map(collectionRow).join('')}</ul></div>`).join('') : emptyState(t('commerce.wear.none'))}</section>`)}
        ${tabPanel('matrix', chosen, matrixPanel(progress))}
        ${tabPanel('codes', chosen, `<div class="columns"><section class="panel"><h2>${escapeHtml(t('commerce.code.redeem'))}</h2><p>${escapeHtml(t('commerce.code.text'))}</p><form method="post" id="redeem-form" class="rename-form" novalidate>${fieldHtml({ fieldId: 'redeem-code', hint: codeWarning(policy.value?.codePolicy), name: 'code', label: t('commerce.code.name'), max: 50, more: 'autocomplete="off" autocapitalize="characters" spellcheck="false"' })}<button type="submit">${escapeHtml(t('commerce.code.use'))}</button><p class="form-feedback" role="status"></p></form><div id="code-prices"></div></section>
          <section class="panel">${panelHead(t('commerce.promo.title'), promotions.length)}${promotions.length ? `<ul class="plain-list">${promotions.map((promotion) => `<li><span class="shop-line">${promotion.reward ? rewardArt(promoReward(promotion)) : shopArt(':code')}<span><strong><code>${escapeHtml(promotion.promoCode)}</code></strong> ${escapeHtml(discountText(promotion))}${promotion.description ? `<small dir="auto">${escapeHtml(promotion.description)}</small>` : ''}<small>${isMoment(promotion.endsAt) ? `${escapeHtml(t('commerce.sale.until'))} ${momentOf(promotion.endsAt)}` : escapeHtml(t('commerce.promo.no_end'))}</small></span></span></li>`).join('')}</ul>` : emptyState(t('commerce.promo.none'))}</section>
          <section class="panel">${panelHead(t('commerce.sale.list'), sales.length)}${sales.length ? `<ul class="plain-list">${sales.map(saleRow).join('')}</ul>` : emptyState(t('commerce.sale.none'))}</section></div>`)}`;
      if (policy.value?.needsTwoFactor) $$('[data-cosmetic]', root).forEach(button => { button.disabled = true; });
      keepTab(root);
      wireCategories(root, 'cosmetics', cosmetics);
      wireCategories(root, 'mine', mine);
      $$('[data-cosmetic]', root).forEach((button) => button.addEventListener('click', () => openCosmetic(cosmetics.find((item) => item.code === button.dataset.cosmetic), account.darkMatter, keys.buy, reload, policy.value?.codePolicy)));
      wireThemePreviews(root);
      resumeShopItem(root, 'data-cosmetic');
      wireMatrixSort(root, cosmetics);
      wireWearControls(root, mine, reload);
      animateMatrix(root, progress);
      wireMatrixDetails(root, progress, [...cosmetics, ...mine, ...(policy.value?.items || [])]);
      wireDeeds(root, '[data-claim]', async ({ dataset }) => { await send(`${at}/matrix/claim`, { level: numeric(dataset.claim) }); return t('commerce.matrix.claimed'); }, reload);
      wireDeeds(root, '[data-visit-matrix]', async () => { await send(`${at}/matrix/visit`); return t('commerce.matrix.visited'); }, reload);
      const redeem = $('#redeem-form', root);
      whenSent(redeem, async (fields) => {
        const promoCode = fields.code.value.trim();
        const target = $('#code-prices', root);
        target.innerHTML = '';
        try {
          await send(`${at}/promotions/redeem`, keys.redeem.sign({ promoCode }));
          keys.redeem.done();
          notify({ tone: 'good', id: 'order', text: t('commerce.code.redeemed') });
          page.edited = false;
          shell.refresh();
          return reload();
        } catch (error) {
          // A code for a lower price is used while buying: show what it does.
          if (error.code !== 'discount_needs_a_purchase') throw error;
          const answer = await send(`${at}/promotions/validate`, { promoCode });
          feedback(redeem, reasonOf(error));
          target.innerHTML = answer.prices.length ? dataTable({
            caption: t('commerce.code.prices'), rows: answer.prices, empty: '', columns: [
              { label: t('commerce.checkout.what'), html: (price) => shopLine(rewardArt(price), escapeHtml(priceTarget(price))) },
              { label: t('commerce.price'), number: true, html: (price) => `<s>${escapeHtml(priceText(price, price.regularPrice))}</s> <strong>${escapeHtml(priceText(price, price.price))}</strong>` }
            ]
          }) : '';
        }
      });
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

  const priceTarget = (price) => (price.type === 'cosmetic' ? cosmeticName(price) : price.currency ? named(`commerce.pack.${premiumKey(price.code)}`, price.code) : premiumName(price));
  function priceText(price, amount) {
    if (!price.currency) return darkMatterText(amount);
    const digits = new Intl.NumberFormat('en', { style: 'currency', currency: price.currency }).resolvedOptions().maximumFractionDigits;
    return money({ currency: price.currency, amount: numeric(amount) / 10 ** digits });
  }
  const saleRow = (sale) => `<li><span class="shop-line">${rewardArt(sale)}<span><strong>${escapeHtml(priceTarget(sale))}</strong>${saleNote({ regular: sale.regularPrice ? escapeHtml(priceText(sale, sale.regularPrice)) : '', endsAt: sale.endsAt, stockLeft: sale.stockLeft })}</span></span><strong>${escapeHtml(priceText(sale, sale.price))}</strong></li>`;

  const matrixSource = (item) => `<span>${escapeHtml(t(`commerce.matrix.source_${item.source}`, { count: numeric(item.points), per: numeric(item.per) }))} <small>${escapeHtml(t('commerce.matrix.earned', { points: numeric(item.earned) }))}</small></span>`;
  const matrixLevel = (level) => t('commerce.matrix.level', { level: numeric(level) });
  const matrixBar = (points, total) => total ? `<progress max="${total}" value="${Math.min(points, total)}" aria-label="${escapeHtml(t('commerce.matrix.points_of', { points, total }))}"></progress>` : '';

  // Observe the actual meter and reward rows. The shop opens on Cosmetics,
  // and a long list of unlocks can extend several screens below the meter.
  function animateMatrix(root, progress) {
    const meter = $('.matrix-meter', root);
    if (!meter || !moves() || !window.IntersectionObserver) return;
    const label = $('[data-matrix-count]', meter);
    const bar = $('progress', meter);
    const total = numeric(progress.points), target = numeric(progress.nextLevelAt);
    const finalText = label.textContent;
    let frame;
    function finish() {
      cancelAnimationFrame(frame);
      label.textContent = finalText;
      if (bar) bar.value = Math.min(total, bar.max);
    }
    function fill() {
      if (!bar || !total) return;
      const start = performance.now();
      function tick(now) {
        if (!meter.isConnected || !moves()) return finish();
        const ratio = Math.min(1, Math.max(0, now - start) / 850);
        if (ratio === 1) return finish();
        const value = total * (1 - (1 - ratio) ** 3);
        bar.value = value;
        const points = Math.floor(value);
        label.textContent = target ? t('commerce.matrix.points_of', { points, total: target })
          : t('commerce.matrix.points', { points });
        frame = requestAnimationFrame(tick);
      }
      tick(start);
    }
    const observer = new IntersectionObserver(entries => {
      for (const entry of entries) {
        if (!entry.isIntersecting || !entry.target.isConnected) continue;
        observer.unobserve(entry.target);
        if (!moves()) continue;
        entry.target.classList.add('matrix-reveal');
        if (entry.target === meter) fill();
      }
    });
    observer.observe(meter);
    $$('.matrix-track .is-reached', root).forEach(row => observer.observe(row));
    const stop = root._stopMatrixMotion = () => {
      observer.disconnect();
      finish();
      document.removeEventListener('motionchange', stop);
    };
    document.addEventListener('motionchange', stop);
    whenLeft(root, stop);
  }

  function matrixPanel(progress) {
    const next = numeric(progress.nextLevelAt);
    const points = numeric(progress.points);
    const total = next ? t('commerce.matrix.points_of', { points, total: next }) : t('commerce.matrix.points', { points });
    const row = (level) => {
      const name = rewardName(level.reward);
      const claimable = level.reached && level.reward && !level.claimed;
      const state = level.claimed ? statusChip(t('commerce.matrix.taken'), 'good') : level.reached ? '' : icon('lock');
      return `<li class="${level.reached ? 'is-reached' : ''}">
        <button type="button" class="matrix-link" data-matrix-level="${numeric(level.level)}" aria-haspopup="dialog">
          <span class="rank-badge" aria-hidden="true">${formatNumber(level.level)}</span>
          <span class="shop-line">${rewardArt(level.reward)}<span><span class="sr-only">${escapeHtml(matrixLevel(level.level))} </span><strong>${escapeHtml(name)}</strong><small>${escapeHtml(t('commerce.matrix.points', { points: numeric(level.points) }))}</small></span></span>${state}
        </button>
        ${claimable ? `<button type="button" class="compact-button" data-claim="${numeric(level.level)}" aria-label="${escapeHtml(t('commerce.matrix.claim_named', { name }))}">${escapeHtml(t('commerce.matrix.claim'))}</button>` : ''}
      </li>`;
    };
    return `<section class="panel matrix-head">
      <div class="panel-heading"><h2><button type="button" class="matrix-link" data-matrix-points aria-haspopup="dialog">${escapeHtml(matrixLevel(progress.level))} ${icon('info')}</button></h2>${progress.visitedToday ? statusChip(t('commerce.matrix.visited_today'), 'good') : `<button type="button" data-visit-matrix>${escapeHtml(t('commerce.matrix.visit'))}</button>`}</div>
      <button type="button" class="matrix-link matrix-meter" data-matrix-points aria-haspopup="dialog" aria-label="${escapeHtml(total)}">
        <span data-matrix-count aria-hidden="true">${escapeHtml(total)}</span>
        ${matrixBar(points, next || points)}</button>
      <h3>${escapeHtml(t('commerce.matrix.sources'))}</h3>
      <ul class="fact-list">${progress.sources.map((item) => `<li><button type="button" class="matrix-link" data-matrix-source="${escapeHtml(item.source)}" aria-haspopup="dialog">${icon('matrix')}${matrixSource(item)}</button></li>`).join('')}</ul></section>
      <section class="panel">${panelHead(t('commerce.matrix.track'))}<ol class="matrix-track">${progress.levels.map(row).join('')}</ol></section>`;
  }

  function matrixRewardDetails(reward, items) {
    if (!reward) return `<p>${escapeHtml(rewardName(null))}</p>`;
    const item = items.find((entry) => entry.code === reward.code) || reward;
    const cosmetic = reward.type === 'cosmetic';
    const details = cosmetic ? [cosmeticAbout(item), item.kind && cosmeticKind(item.kind), item.target && unitName(item.target)] : effectLines(item.effects);
    const hours = numeric(item.durationHours);
    if (!cosmetic && hours) details.push(hours % 24 ? t('commerce.lasts_hours', { count: hours }) : t('commerce.lasts_days', { count: hours / 24 }));
    return `<div class="shop-preview">${rewardArt(reward)}<div><h3>${escapeHtml(rewardName({ ...item, type: reward.type }))}</h3>
      ${item.rarity ? rarityChip(item.rarity) : ''}${details.filter(Boolean).map((text) => `<p>${escapeHtml(text)}</p>`).join('')}
      <p class="field-hint">${escapeHtml(t(cosmetic ? 'commerce.matrix.cosmetic' : 'commerce.matrix.booster'))}</p></div></div>`;
  }

  function matrixDetails(progress, selection, items) {
    const level = progress.levels.find((entry) => String(entry.level) === selection.matrixLevel);
    const points = numeric(progress.points);
    const target = numeric(level ? level.points : progress.nextLevelAt);
    const fact = (key, value) => `<div><dt>${escapeHtml(t(`commerce.matrix.${key}`))}</dt><dd>${formatNumber(value)}</dd></div>`;
    const sources = progress.sources.filter((item) => !selection.matrixSource || item.source === selection.matrixSource);
    const status = level?.claimed ? 'taken' : level?.reached ? level.reward ? 'ready' : 'reached' : !target && progress.levels.length ? 'complete' : '';
    return `<div class="dialog-heading"><h2 id="matrix-title">${escapeHtml(matrixLevel(level?.level ?? progress.level))}</h2><button type="button" class="tool" data-close autofocus aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></div>
      ${level ? matrixRewardDetails(level.reward, items) : ''}
      <p>${escapeHtml(t('commerce.matrix.about'))}</p>
      <dl>${fact('total', points)}${target ? fact('threshold', target) + fact('remaining', Math.max(0, target - points)) : ''}</dl>
      ${matrixBar(points, target)}${status ? statusChip(t(`commerce.matrix.${status}`), 'good') : ''}
      <h3>${escapeHtml(t('commerce.matrix.sources'))}</h3>
      <ul>${sources.map((item) => `<li>${matrixSource(item)}<p class="field-hint">${escapeHtml(t(`commerce.matrix.${item.source}_rule`))}</p></li>`).join('')}</ul>`;
  }

  function wireMatrixDetails(root, progress, items) {
    $$('[data-matrix-points], [data-matrix-source], [data-matrix-level]', root).forEach((button) => button.addEventListener('click', () => {
      const dialog = document.createElement('dialog');
      dialog.className = 'matrix-details';
      dialog.setAttribute('aria-labelledby', 'matrix-title');
      dialog.innerHTML = matrixDetails(progress, button.dataset, items);
      document.body.append(dialog);
      dialog.addEventListener('close', () => dialog.remove(), { once: true });
      openDialog(dialog);
    }));
  }

  // Reuse the published, site-owned palette swatches. No user CSS or server
  // preference changes are necessary to compare versions inside a dialog.
  function previewPalettes(code) {
    if (code === 'matrix-complete' || code === 'architect-theme') return [code, code + '-light'];
    if (!/^(spring|summer|autumn|winter|oled|terminal|underground|heroes|pop)-dark$/.test(code)) return null;
    return [code, code.replace(/-dark$/, '-light')];
  }

  function wireThemePreviews(root) {
    $$('[data-theme-preview]', root).forEach(button => button.addEventListener('click', () =>
      button.closest('[data-card]').querySelector('[data-thing]')?.click()));
  }

  function themeSample() {
    const choices = [t('account.look.variant.dark'), t('account.look.variant.light'), t('commerce.theme.current')];
    return `<section class="matrix-sample">
      <div role="group" aria-label="${escapeHtml(t('commerce.theme.preview'))}">
        ${choices.map((name,index) => `<button type="button" class="secondary compact-button" data-try-palette="${index}" aria-pressed="false">${escapeHtml(name)}</button>`).join('')}
      </div>
      <div class="sample-panel" aria-hidden="true">
        <strong>${escapeHtml(t('page.overview'))}</strong><span>${escapeHtml(t('page.buildings'))}</span>
        <div>${icon('metal')}${escapeHtml(t('shell.resource.metal'))} · ${formatNumber(1260)}</div>
        <div>${icon('crystal')}${escapeHtml(t('shell.resource.crystal'))} · ${formatNumber(840)}</div>
        <b>${escapeHtml(t('gameplay.build_level', { level: 2 }))}</b>
      </div><small>${escapeHtml(t('commerce.theme.hint'))}</small>
    </section>`;
  }

  function wireThemeSample(dialog, code) {
    const pair = previewPalettes(code);
    if (!pair || !dialog) return;
    const sample = dialog.querySelector('.matrix-sample');
    if (!sample) return;
    const buttons = sample.querySelectorAll('[data-try-palette]');
    let applied = '';
    function paint(index) {
      if (applied) dialog.classList.remove(applied);
      applied = pair[index] ? 'swatch-' + pair[index] : '';
      if (applied) dialog.classList.add(applied);
      buttons.forEach((button, i) => button.setAttribute('aria-pressed', String(i === index)));
    }
    buttons.forEach((button,index) => button.addEventListener('click', () => paint(index)));
    dialog.addEventListener('close', () => paint(2), { once: true });
    paint(0);
  }

  function skinPreview(code) {
    if (previewPalettes(code)) return themeSample();
    const targets = new Map([
      ['solar-foundry', ['building-skin', 'metal_mine']],
      ['signal-facade', ['building-skin', 'metal_mine']],
      ['neon-fleet-trail', ['ship-skin', 'bomber']],
      ['matrix-cruiser', ['ship-skin', 'cruiser']],
      ['matrix-battleship', ['ship-skin', 'battleship']],
      ['signal-hull', ['ship-skin', 'cruiser']],
      ['matrix-decoration', ['decoration', 'terraformer']],
      ['signal-beacon', ['decoration', 'terraformer']]
    ]);
    const target = targets.get(code);
    if (!target || typeof art === 'undefined') return '';
    const [slot, key] = target;
    const portrait = art.html(key, { size: 320, lazy: false, catalogue: true });
    return portrait ? `<div class="skin-preview" data-${slot}="${code}" aria-hidden="true">${portrait}</div>` : '';
  }

  function openCosmetic(item, balance, keys, reload, codePolicy) {
    if (item.owned || item.unlocked === false || (Number.isInteger(item.stockRemaining) && item.stockRemaining <= 0)) return;
    const regular = numeric(item.sale?.price ?? item.price);
    const price = regular;
    let quote;
    formDialog({
      title: t('commerce.purchase.title', { name: cosmeticName(item) }), submit: t('commerce.purchase.pay', { price: darkMatterText(price) }),
      fields: `<div class="shop-preview">${shopArt(item.code, 'cosmetic')}<p>${escapeHtml(cosmeticAbout(item))}</p></div>${cosmeticStock(item)}${skinPreview(item.code)}<dl class="plan-facts"><div>${icon('shop')}<dt>${escapeHtml(t('commerce.price'))}</dt><dd data-price>${darkMatter(price)}</dd></div><div>${icon('darkMatter')}<dt>${escapeHtml(t('commerce.balance'))}</dt><dd data-balance>${darkMatter(balance)}</dd></div></dl><div class="rename-form">${fieldHtml({ fieldId: 'cosmetic-code', hint: codeWarning(codePolicy), name: 'code', label: t('commerce.code.label'), required: false, max: 50, more: 'autocomplete="off" autocapitalize="characters" spellcheck="false"' })}<button type="button" class="secondary" data-try>${escapeHtml(t('commerce.code.try'))}</button></div>`,
      opened: form => {
        if (item.kind === 'theme') wireThemeSample(form.closest('dialog'), item.code);
        quote = wirePurchasePrice(form, item, regular, numeric(balance), true);
      },
      task: async (fields, form) => {
        const price = quote.current();
        if (price === null) return false;
        const promoCode = fields.code.value.trim();
        try {
          await send('/api/shop-enhanced/purchases', keys.sign({ cosmetic: item.code, price, ...(promoCode ? { promoCode } : {}) }));
        } catch (error) { return quote.refused(error); }
        keys.done();
        shell.refresh();
        // Keep the paid transaction independent from the optional wear request.
        const dialog = form.closest('dialog');
        if (dialog.open) dialog.addEventListener('close', () => offerWear(item, reload), { once: true });
        else {
          reload();
          return t('commerce.purchase.done', { name: cosmeticName(item) });
        }
      }
    });
  }

