  async function loadMatrixShop(root) {
    const reload = () => loadMatrixShop(root);
    loading(root, 'Decoding Matrix catalogue…');
    try {
      const [cosmetics, promotions, sales, progress] = await Promise.all([api('/api/shop-enhanced/cosmetics'), api('/api/shop-enhanced/promotions'), api('/api/shop-enhanced/flash-sales'), api('/api/shop-enhanced/matrix/progress')]);
      root.innerHTML = `<section class="hero-panel matrix-hero"><span class="eyebrow">Matrix clearance level ${formatNumber(progress.level)}</span><h2>${formatNumber(progress.points)} / ${formatNumber(progress.nextLevelAt)} points</h2><progress max="${numeric(progress.nextLevelAt)}" value="${numeric(progress.points)}"></progress></section><section class="panel"><div class="panel-heading"><h2>Cosmetic signal vault</h2><span class="count-badge">${cosmetics.length}</span></div><div class="card-grid">${cosmetics.map((item) => `<article class="shop-card ${item.matrixOnly ? 'matrix-only' : ''}"><span class="rarity">${escapeHtml(item.rarity)}</span><h3>${escapeHtml(item.name)}</h3><small>${item.matrixOnly ? 'Matrix clearance required' : 'Standard catalogue'}</small></article>`).join('')}</div></section><section class="dashboard-grid"><article class="panel"><h2>Active promotions</h2>${promotions.map((promo) => `<p><strong>${escapeHtml(promo.promoCode)}</strong> · ${formatNumber(promo.discountPercent)}%</p>`).join('') || '<div class="empty-state compact">No promotions are active.</div>'}</article><article class="panel"><h2>Flash signals</h2>${sales.map((sale) => `<p><strong>${formatNumber(sale.discountPercent)}% reduction</strong> · ${formatDuration(sale.endsInSeconds)} remaining</p>`).join('') || '<div class="empty-state compact">No flash sales are active.</div>'}</article></section>`;
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

