  // --- Buying Dark Matter with money -------------------------------------------------------

  /** Shown wherever a payment is not real, so that nobody takes one for the other. */
  const testMark = () => `<p class="callout test-mode">${escapeHtml(t('commerce.test_mode'))}</p>`;

  function packList(offer) {
    if (!offer.providers.length || !offer.packs.length) {
      return `<section class="panel empty-page">${icon('shop')}<h2>${escapeHtml(t('commerce.buy.unavailable'))}</h2><p>${escapeHtml(t('commerce.buy.unavailable_text'))}</p></section>`;
    }
    const price = (item) => `<li><strong>${escapeHtml(money(item))}</strong>${item.regular ? saleNote({ regular: escapeHtml(money(item.regular)), endsAt: item.saleEndsAt, stockLeft: item.stockLeft }) : ''}</li>`;
    return `<section class="order-section"><h2>${escapeHtml(t('commerce.tab.buy'))}</h2>${offer.providers.every((provider) => provider.isTest) ? testMark() : ''}<p>${escapeHtml(t('commerce.buy.about'))}${offer.supportsGifts ? ' ' + escapeHtml(t('commerce.pack_gift.options')) : ''}</p><ul class="order-grid">${offer.packs.map((pack) => orderCard({
      symbol: 'darkMatter', portrait: shopArt(pack.code, 'pack'), title: darkMatterText(pack.darkMatter), about: t('commerce.buy.once'), key: pack.code,
      body: `<ul class="money-list">${pack.prices.map(price).join('')}</ul>`,
      action: `${offer.supportsGifts ? `<button type="button" class="secondary" data-gift-pack data-pack="${escapeHtml(pack.code)}">${icon('darkMatter')}${escapeHtml(t('commerce.pack_gift.send'))}</button>` : ''}<button type="button" data-pack="${escapeHtml(pack.code)}" aria-label="${escapeHtml(t('commerce.buy.choose_named', { name: darkMatterText(pack.darkMatter) }))}">${escapeHtml(t('commerce.buy.choose'))}</button>`
    })).join('')}</ul></section>`;
  }

  function packDelivery(fields) {
    if (fields.delivery.value === 'self') return {};
    if (fields.delivery.value === 'code') return { giftCode: true };
    const giftTo = fields.recipient.value.trim();
    if (fields.delivery.value !== 'player' || !giftTo) throw new Error(t('commerce.error.gift_recipient_invalid'));
    return { giftTo };
  }

  const sellerLines = (seller) => [seller.name, seller.address, seller.contact, seller.taxId && t('commerce.buy.tax_id', { id: seller.taxId })].filter(Boolean);

  /**
   * Everything a buyer must know before being sent to the payment page: what,
   * how much, from whom, and under which terms. Nothing is ticked beforehand.
   */
  function openCheckout(offer, pack, gift = false, returnItem = null) {
    const keys = orderKeys();
    const manyCurrencies = pack.prices.length > 1;
    const preferred = pack.prices.some(price => price.currency === offer.preferredCurrency) ? offer.preferredCurrency : '';
    const regional = (country) => ({
      US: 'USD', GB: 'GBP', CA: 'CAD', AU: 'AUD', NZ: 'NZD', CH: 'CHF', LI: 'CHF', BR: 'BRL', SE: 'SEK',
      NO: 'NOK', DK: 'DKK', PL: 'PLN', IN: 'INR', JP: 'JPY', MX: 'MXN', SG: 'SGD', ZA: 'ZAR', CZ: 'CZK'
    }[country] || ('AT BE BG CY DE EE ES FI FR GR HR IE IT LT LU LV MT NL PT SI SK'.split(' ').includes(country) ? 'EUR' : ''));
    let region;
    try { region = new Intl.Locale(navigator.language).region; } catch { /* No billing country inferred. */ }
    const suggested = [preferred, regional(region), 'EUR'].find(code => pack.prices.some(price => price.currency === code)) || '';
    let found = null; // A code that was tried: { code, prices }.
    const seller = sellerLines(offer.seller);
    const consent = (name, text, link = '') => `<div class="field field-check"><input type="checkbox" id="buy-${name}" name="${name}" required aria-describedby="buy-${name}-error"><label for="buy-${name}">${escapeHtml(text)}${link}</label><p class="field-error" id="buy-${name}-error" hidden></p></div>`;
    formDialog({
      title: t('commerce.checkout.title'), submit: t('commerce.checkout.pay_plain'),
      fields: `<div data-test-mark>${offer.providers.every((provider) => provider.isTest) ? testMark() : ''}</div>
        <dl class="checkout-facts"><div><dt>${escapeHtml(t('commerce.checkout.what'))}</dt><dd>${shopLine(shopArt(pack.code, 'pack'), darkMatterNamed(pack.darkMatter))}</dd></div><div><dt>${escapeHtml(t('commerce.checkout.total'))}</dt><dd data-total aria-live="polite">${manyCurrencies ? escapeHtml(t('commerce.checkout.choose_currency')) : escapeHtml(money(pack.prices[0]))}</dd></div><div><dt>${escapeHtml(t('commerce.checkout.seller'))}</dt><dd>${seller.length ? seller.map((line) => `<span dir="auto">${escapeHtml(line)}</span>`).join('') : escapeHtml(t('commerce.checkout.no_seller'))}</dd></div></dl><p class="field-hint">${escapeHtml(t('commerce.checkout.tax'))}</p>
        ${offer.supportsGifts ? `${choiceHtml({ fieldId: 'buy-delivery', name: 'delivery', label: t('commerce.pack_gift.delivery'), value: gift ? 'player' : 'self', options: [['self', t('commerce.pack_gift.self')], ['player', t('commerce.pack_gift.player')], ['code', t('commerce.pack_gift.code')]] })}
        <div data-recipient hidden>${fieldHtml({ fieldId: 'buy-recipient', name: 'recipient', label: t('commerce.pack_gift.recipient'), max: 50, hint: t('commerce.pack_gift.player_warning'), more: 'disabled autocomplete="off" autocapitalize="off" spellcheck="false"' })}</div>
        <p data-code-note class="callout" hidden>${escapeHtml(t('commerce.pack_gift.code_warning'))}${offer.giftCodeDays ? ' ' + escapeHtml(t('commerce.pack_gift.validity', { days: offer.giftCodeDays })) : ''}</p>` : ''}
        ${manyCurrencies ? choiceHtml({ fieldId: 'buy-currency', name: 'currency', value: suggested, label: t('commerce.checkout.currency'), empty: t('social.choose'), options: pack.prices.map((price) => [price.currency, `${price.currency} – ${money(price)}`]) }) : `<input type="hidden" name="currency" value="${escapeHtml(pack.prices[0].currency)}">`}
        ${choiceHtml({ fieldId: 'buy-provider', name: 'provider', label: t('commerce.checkout.provider'), empty: t('social.choose'), options: offer.providers.map((provider) => [provider.provider, provider.isTest ? t('commerce.checkout.provider_test', { name: providerName(provider.provider) }) : providerName(provider.provider)]) })}
        ${choiceHtml({ fieldId: 'buy-country', name: 'country', label: t('commerce.checkout.country'), empty: t('social.choose'), options: countries(offer.allowedCountries) })}
        <div class="rename-form">${fieldHtml({ fieldId: 'buy-code', hint: codeWarning(offer.codePolicy), name: 'code', label: t('commerce.code.label'), required: false, max: 50, more: 'autocomplete="off" autocapitalize="characters" spellcheck="false"' })}<button type="button" class="secondary" data-try>${escapeHtml(t('commerce.code.try'))}</button></div>
        <p class="field-hint">${escapeHtml(t('public.returns.rights'))}</p>
        <fieldset class="consents"><legend>${escapeHtml(t('commerce.checkout.consents'))}</legend>${consent('terms', t('commerce.checkout.terms', { version: offer.termsVersion ?? '' }), ` <a href="/terms" target="_blank" rel="noopener">${escapeHtml(t('commerce.checkout.read_terms'))}</a>`)}${consent('now', t('commerce.checkout.now'), ` <a href="/returns" target="_blank" rel="noopener">${escapeHtml(t('page.returns'))}</a>`)}${offer.minimumAge ? consent('age', t('commerce.checkout.age', { age: numeric(offer.minimumAge) })) : ''}</fieldset>
        <p class="field-hint">${escapeHtml(t('commerce.checkout.next'))}</p>`,
      opened: (form) => {
        const fields = form.elements;
        const draw = () => {
          const total = totalOf(fields);
          $('[data-total]', form).innerHTML = total ? `${total.regular ? `<s>${escapeHtml(total.regular)}</s> ` : ''}${escapeHtml(total.text)}` : escapeHtml(t('commerce.checkout.choose_currency'));
          $('[type="submit"]', form).textContent = total ? t('commerce.checkout.pay', { price: total.text }) : t('commerce.checkout.pay_plain');
          const provider = offer.providers.find((item) => item.provider === fields.provider.value);
          if (provider) $('[data-test-mark]', form).innerHTML = provider.isTest ? testMark() : '';
        };
        if (manyCurrencies && !preferred) {
          let manual = false;
          fields.currency.addEventListener('change', () => { manual = true; });
          fields.country.addEventListener('change', () => {
            const code = regional(fields.country.value);
            if (!manual && pack.prices.some(price => price.currency === code)) {
              fields.currency.value = code;
              fields.currency.dispatchEvent(new Event('change', { bubbles: true }));
              manual = false;
            }
          });
        }
        const delivery = () => {
          const player = fields.delivery.value === 'player';
          $('[data-recipient]', form).hidden = fields.recipient.disabled = !player;
          $('[data-code-note]', form).hidden = fields.delivery.value !== 'code';
        };
        if (offer.supportsGifts) {
          fields.delivery.addEventListener('change', delivery);
          delivery();
        }
        ['currency', 'provider'].forEach((name) => fields[name].addEventListener('change', draw));
        fields.code.addEventListener('input', () => { if (found) { found = null; draw(); } });
        $('[data-try]', form).addEventListener('click', (event) => withButtonLock(event.currentTarget, async () => {
          const code = fields.code.value.trim();
          feedback(form, '');
          if (!code) return;
          try {
            const answer = await send('/api/shop-enhanced/promotions/validate', { promoCode: code });
            const prices = answer.prices.filter((price) => price.code === pack.code && price.currency);
            if (!prices.length) throw new Error(t('commerce.error.code_not_applicable'));
            found = { code, prices };
            draw();
            feedback(form, t('commerce.code.works'));
          } catch (error) { found = null; draw(); feedback(form, reasonOf(error), true); }
        }));
        draw();
      },
      task: async (fields, form) => {
        const total = totalOf(fields);
        const code = fields.code.value.trim();
        // The buyer agrees to a price that was shown, not to one still to be found.
        if (code && found?.code !== code) throw new Error(t('commerce.code.try_first'));
        const answer = await send('/api/payments/orders', keys.sign({
          ...(offer.supportsGifts ? packDelivery(fields) : {}), pack: pack.code, currency: fields.currency.value, provider: fields.provider.value, country: fields.country.value,
          acceptTerms: fields.terms.checked, termsVersion: offer.termsVersion, acceptImmediateDelivery: fields.now.checked, confirmAge: Boolean(fields.age?.checked),
          locale: language, ...(code ? { promoCode: code } : {}), shownAmountMinor: total.minor
        }));
        keys.done();
        rememberTopUp(answer.order, returnItem);
        $('[type="submit"]', form).disabled = true;
        if (!answer.redirectUrl || !await visitDestination(answer.redirectUrl)) window.location.assign(`/shop?order=${id(answer.order.id)}`);
      }
    });

    /** The price that is shown, which the server compares with its own. */
    function totalOf(fields) {
      const price = pack.prices.find((item) => item.currency === fields.currency.value);
      if (!price) return null;
      const reduced = found?.prices.find((item) => item.currency === price.currency);
      const minor = reduced ? numeric(reduced.price) : numeric(price.amountMinor);
      // Not every currency has cents: the server gives the price in both forms.
      const digits = new Intl.NumberFormat('en', { style: 'currency', currency: price.currency }).resolvedOptions().maximumFractionDigits;
      return { minor, text: reduced ? money({ currency: price.currency, amount: minor / 10 ** digits }) : money(price), regular: reduced && minor < numeric(price.amountMinor) ? money(price) : '' };
    }
  }


  // A single tab-local pointer for the payment redirect. Never persist codes
  // entered by the player, gift recipients, amounts or a destination URL.
  const TOP_UP_RETURN = 'universus.shop-return';
  function rememberTopUp(order, item) {
    if (!order?.reference || !item) return;
    try {
      sessionStorage.setItem(TOP_UP_RETURN, JSON.stringify({
        order: order.reference, item: item.code, cosmetic: item.cosmetic
      }));
    } catch { /* A return shortcut is optional. */ }
  }

  function topUpReturn(order) {
    if (orderState(order) !== 'paid' || !order.credited) return '';
    let saved;
    try { saved = JSON.parse(sessionStorage.getItem(TOP_UP_RETURN)); }
    catch { return ''; }
    if (!saved || saved.order !== order.reference || typeof saved.item !== 'string'
      || !/^[a-z0-9_-]{1,60}$/i.test(saved.item)) return '';
    const path = saved.cosmetic ? '/matrix-shop?tab=cosmetics' : '/shop?tab=items';
    return `<p class="topup-return"><a class="button" href="${path}&amp;resume=${id(saved.item)}">${escapeHtml(t('commerce.topup.back'))}</a>
      <span class="field-hint">${escapeHtml(t('commerce.topup.recheck'))}</span></p>`;
  }

  // --- One order, and the way back from the payment page -----------------------------------

  /** Nothing more is expected of these by itself. */
  const ORDER_OVER = ['paid', 'failed', 'cancelled', 'expired', 'partly_refunded', 'refunded', 'disputed', 'chargeback_won', 'chargeback_lost'];
  const codeReady = (order) => order.giftCode && !order.giftRedeemed && !order.credited
    && !['waiting', 'refused'].includes(order.review) && ['paid', 'chargeback_won'].includes(order.status);
  const orderTone = (order) => (codeReady(order) ? 'warn' : order.status === 'paid' && (order.credited || order.giftRedeemed) ? 'good' : ['failed', 'chargeback_lost', 'disputed'].includes(order.status) ? 'danger' : ['created', 'pending'].includes(order.status) ? 'warn' : '');
  /** Paid is not credited: only what the server has booked counts as done. */
  function orderState(order) {
    if (order.review === 'waiting') return 'review';
    if (order.review === 'refused') return 'review_refused';
    if (codeReady(order)) return 'gift_ready';
    if (order.status === 'paid' && order.giftCode && order.giftRedeemed) return 'gift_redeemed';
    if (order.status === 'paid' && (order.giftDirect || order.giftTo) && order.credited) return 'gift_sent';
    if (order.status === 'paid' && !order.credited) return 'paid_waiting';
    return order.status;
  }
  const orderStatus = (order) => named(`commerce.order_state.${orderState(order)}`, order.status);

  function giftDeadline(expiresAt) {
    if (!expiresAt) return '';
    const label = expiresAt * 1000 <= serverNow() ? t('commerce.pack_gift.expired') : t('commerce.pack_gift.redeem_by');
    return `<span data-gift-deadline>${escapeHtml(label)} ${momentOf(expiresAt)}</span>`;
  }

  function deliveryNote(order) {
    if (order.giftCode) return escapeHtml(t('commerce.pack_gift.code')) + (order.giftExpiresAt && codeReady(order) ? ' · ' + giftDeadline(order.giftExpiresAt) : '');
    if (order.giftDirect && !order.giftTo) return escapeHtml(t('commerce.pack_gift.player'));
    if (order.giftTo) return `${escapeHtml(t('commerce.gift.you_to'))} <bdi>${escapeHtml(order.giftTo)}</bdi>`;
    return '';
  }

  function orderSupport(order) {
    const state = orderState(order);
    const subject = state === 'failed' ? 'payment_error' : state === 'paid_waiting' ? 'missing_delivery' : 'other';
    return `<a href="/support?category=sales&amp;subject=${subject}&amp;order=${id(order.id)}">${escapeHtml(t('page.support'))}</a>
      <a href="/support?category=withdrawal&amp;order=${id(order.id)}">${escapeHtml(t('social.support.withdrawal'))}</a>`;
  }

  function orderTable(orders) {
    return dataTable({
      caption: t('commerce.orders_caption'), rows: orders, empty: t('commerce.orders_empty'), columns: [
        { label: t('commerce.checkout.what'), html: (order) => `<a href="/shop?order=${id(order.id)}">${shopLine(shopArt(order.pack, 'pack'), escapeHtml(darkMatterText(order.darkMatter)))}</a><small class="button-row">${orderSupport(order)}</small>${deliveryNote(order) ? `<small>${deliveryNote(order)}</small>` : ''}${order.isTest ? ` <span class="status-chip">${escapeHtml(t('commerce.test'))}</span>` : ''}` },
        { label: t('commerce.price'), number: true, value: (order) => money(order.price) },
        { label: t('commerce.order.date'), html: (order) => momentOf(order.createdAt) },
        { label: t('commerce.order.state'), html: (order) => statusChip(orderStatus(order), orderTone(order)) }
      ]
    });
  }

  /** Only the explicit issue response contains a code. Do not retain it in
   * the order, navigation history or notifications. */
  async function issueGiftCode(root, order) {
    if (!codeReady(order)) return;
    if (!await confirmAction({
      title: t('commerce.pack_gift.issue'), confirm: t('commerce.pack_gift.issue'),
      text: t('commerce.pack_gift.rotate_warning'), danger: true
    }) || !root.isConnected) return;
    try {
      const { code, expiresAt } = await send(`/api/payments/orders/${id(order.id)}/gift-code`, {});
      if (!root.isConnected) return;
      const deadline = giftDeadline(expiresAt);
      const note = $('[data-gift-delivery]', root);
      if (note && expiresAt) note.innerHTML = deliveryNote({ ...order, giftExpiresAt: expiresAt });
      const dialog = document.createElement('dialog');
      dialog.setAttribute('aria-labelledby', 'issued-title');
      dialog.innerHTML = `<h2 id="issued-title">${escapeHtml(t('commerce.pack_gift.code'))}</h2><p id="issued-warning">${escapeHtml(t('commerce.pack_gift.secret'))} ${deadline}</p>
        <textarea readonly rows="3" dir="ltr" autocomplete="off" spellcheck="false" aria-labelledby="issued-title" aria-describedby="issued-warning"></textarea>
        <p role="status"></p><div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.close'))}</button><button type="button" data-copy-pack>${escapeHtml(t('account.copy'))}</button></div>`;
      const field = $('textarea', dialog);
      field.value = code;
      $('[data-copy-pack]', dialog).addEventListener('click', async () => {
        field.select();
        try {
          await navigator.clipboard.writeText(field.value);
          $('[role="status"]', dialog).textContent = t('account.copied');
        } catch { $('[role="status"]', dialog).textContent = t('account.copy_failed'); }
      });
      const erase = () => { field.value = ''; dialog.remove(); window.removeEventListener('pagehide', erase); };
      whenLeft(root, erase);
      dialog.addEventListener('close', erase, { once: true });
      window.addEventListener('pagehide', erase, { once: true });
      document.body.append(dialog);
      openDialog(dialog);
      field.select();
    } catch (error) { tellRefusal(error); }
  }

  // This is the original checkout declaration, independent of later refunds,
  // disputes and gift redemption. Never infer it from status or credit.
  function receiptConsent(order) {
    if (order.acceptedTerms !== true || order.immediateDelivery !== true) return '';
    const when = Number.isSafeInteger(order.acceptedAt)
      ? escapeHtml(t('commerce.receipt.accepted')) + ' ' + momentOf(order.acceptedAt) : '';
    const terms = order.termsVersion ? escapeHtml(t('commerce.receipt.version', { value: order.termsVersion })) : '';
    return `<p class="field-hint" data-receipt-consent>${escapeHtml(t('commerce.receipt.immediate'))}
      <small>${[when, terms].filter(Boolean).join(' · ')}</small></p>`;
  }

  async function showOrder(root, wanted) {
    const reload = () => showOrder(root, wanted);
    const CHECK_EVERY = 5000;
    const CHECKS = 60;
    let checks = 0;
    window.clearTimeout(root._orderTimer);
    whenLeft(root, () => { checks = CHECKS; window.clearTimeout(root._orderTimer); });
    loading(root, t('gameplay.loading'));

    const policy = captureApi('/api/shop');
    async function look(isFirst) {
      const [order, shop] = await Promise.all([
        api(`/api/payments/orders/${id(wanted)}${isFirst ? '' : '/check'}`, isFirst ? {} : { method: 'POST', body: '{}' }),
        policy
      ]);
      if (!root.isConnected) return;
      const previous = root.dataset.orderState;
      const state = orderState(order.order ?? order);
      if (previous !== `${state}`) draw(order.order ?? order, shop.value);
      root.dataset.orderState = state;
      if (['created', 'pending', 'paid_waiting'].includes(state) && checks < CHECKS) {
        checks += 1;
        root._orderTimer = window.setTimeout(() => look(false).catch(() => {
          // The next look tells; the page never guesses.
          root._orderTimer = window.setTimeout(() => look(true).catch(() => {}), CHECK_EVERY);
        }), checks === 1 ? 500 : CHECK_EVERY);
      } else if (state === 'paid' || state === 'gift_sent' || state === 'gift_redeemed') shell.refresh();
    }

    function draw(order, shop) {
      const blocked = shop?.needsTwoFactor;
      const state = orderState(order);
      const isWaiting = ['created', 'pending', 'paid_waiting'].includes(state);
      const back = query().get('cancelled') === '1' && isWaiting;
      const about = `commerce.order_about.${back ? 'came_back' : state}`;
      const canPay = !order.review || ['none', 'approved'].includes(order.review);
      const delivery = deliveryNote(order);
      const canIssue = codeReady(order);
      const reversed = delivery && ['refunded', 'partly_refunded', 'disputed', 'chargeback_lost'].includes(state);
      root.innerHTML = `<p class="back-link"><a href="/shop?tab=history">${escapeHtml(t('commerce.order.back'))}</a></p>
        <section class="panel order-page" data-state="${escapeHtml(state)}">${order.isTest ? testMark() : ''}<div role="status"><h2>${escapeHtml(orderStatus(order))}</h2><p>${escapeHtml(!reversed && texts[about] ? t(about, { amount: darkMatterText(order.darkMatter) }) : '')}</p></div>${isWaiting && !back ? `<p class="loading-line"><span class="spinner" aria-hidden="true"></span>${escapeHtml(t('commerce.order.checking'))}</p>` : ''}
        ${delivery ? `<p data-gift-delivery>${delivery}</p>` : ''}
        ${canIssue || (canPay && isWaiting) ? purchaseNotice(shop) : ''}
        <dl class="checkout-facts"><div><dt>${escapeHtml(t('commerce.checkout.what'))}</dt><dd>${shopLine(shopArt(order.pack, 'pack'), darkMatterNamed(order.darkMatter))}</dd></div><div><dt>${escapeHtml(t('commerce.price'))}</dt><dd>${escapeHtml(money(order.price))}</dd></div><div><dt>${escapeHtml(t('commerce.checkout.provider'))}</dt><dd>${escapeHtml(providerName(order.provider))}</dd></div><div><dt>${escapeHtml(t('commerce.order.date'))}</dt><dd>${momentOf(order.createdAt)}</dd></div><div><dt>${escapeHtml(t('commerce.order.number'))}</dt><dd><code>${escapeHtml(order.reference)}</code></dd></div></dl>
        ${receiptConsent(order)}
        ${topUpReturn(order)}
        <p class="button-row">${orderSupport(order)} <a href="/returns">${escapeHtml(t('page.returns'))}</a></p>
        <div class="button-row">${canIssue ? `<button type="button" data-issue-pack${blocked ? ' disabled' : ''}>${escapeHtml(t('commerce.pack_gift.issue'))}</button>` : ''}${['created', 'pending'].includes(state) && canPay ? `<button type="button" data-pay${blocked ? ' disabled' : ''}>${escapeHtml(t('commerce.order.pay'))}</button><button type="button" class="secondary" data-stop>${escapeHtml(t('commerce.order.cancel'))}</button>` : ''}${state === 'review' ? `<button type="button" class="secondary" data-stop>${escapeHtml(t('commerce.order.cancel'))}</button>` : ''}${ORDER_OVER.includes(order.status) ? `<a class="button" href="/shop">${escapeHtml(t('commerce.order.to_shop'))}</a>` : ''}</div></section>`;
      const issue = $('[data-issue-pack]', root);
      issue?.addEventListener('click', () => withButtonLock(issue, () => issueGiftCode(root, order)));
      const pay = $('[data-pay]', root);
      pay?.addEventListener('click', () => withButtonLock(pay, async () => {
        try {
          const answer = await send(`/api/payments/orders/${id(order.id)}/checkout`, { locale: language });
          if (!answer.redirectUrl || !await visitDestination(answer.redirectUrl)) again();
        } catch (error) { tellRefusal(error); again(); }
      }));
      wireDeeds(root, '[data-stop]', async () => {
        await send(`/api/payments/orders/${id(order.id)}/cancel`);
        return t('commerce.order.cancelled');
      }, again);
      finish(root);
    }
    const again = () => { delete root.dataset.orderState; reload(); };

    try {
      delete root.dataset.orderState;
      await look(true);
      root.setAttribute('aria-busy', 'false');
    } catch (error) { failure(root, error, reload); }
  }

