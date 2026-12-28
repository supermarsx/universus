// Billing controls and notices live outside the player-customisable game skin.
  const funding = (() => {
    const providers = new Set(['buymeacoffee.com', 'ko-fi.com', 'patreon.com', 'paypal.me', 'opencollective.com',
      'buy.stripe.com', 'paymentlink.mollie.com', 'gofundme.com', 'liberapay.com']);
    function destination(input, kind) {
      let url;
      try { url = new URL(input); } catch { return null; }
      if (url.protocol !== 'https:' || url.username || url.password || url.port) return null;
      if (kind === 'checkout' || kind === 'portal') {
        return url.hostname === (kind === 'checkout' ? 'checkout.stripe.com' : 'billing.stripe.com') ? url : null;
      }
      const host = url.hostname.replace(/^www\./, '');
      if (url.hash || url.href !== input) return null;
      const path = url.pathname + url.search;
      return providers.has(host) && /^\/[\w-]+\/?$/.test(path)
        || host === 'paypal.com' && /^\/donate\?hosted_button_id=[\w-]+$/.test(path)
        || host === 'github.com' && /^\/sponsors\/[\w-]+\/?$/.test(path)
        || host === 'gofundme.com' && /^\/f\/[\w-]+\/?$/.test(path)
        || host === 'patreon.com' && /^\/c\/[\w-]+\/?$/.test(path)
        || host === 'liberapay.com' && /^\/[\w-]+\/donate\/?$/.test(path) ? url : null;
    }
    function amount(raw) {
      if (!/^\d{1,4}([.,]\d{1,2})?$/.test(raw)) return 0;
      const [whole, fraction = ''] = raw.split(/[.,]/);
      const cents = Number(whole) * 100 + Number(fraction.padEnd(2, '0'));
      return cents >= 100 && cents <= 100000 ? cents : 0;
    }
    const money = (cents, currency) => new Intl.NumberFormat(language, { style: 'currency', currency }).format(cents / 100);
    function pricing(data) {
      let region;
      try { region = new Intl.Locale(navigator.language).region; } catch { /* No explicit region. */ }
      const local = { US:'USD', GB:'GBP', CA:'CAD', AU:'AUD', NZ:'NZD', CH:'CHF', LI:'CHF', BR:'BRL', SE:'SEK', NO:'NOK', DK:'DKK', PL:'PLN' }[region];
      const prices = data.prices || [];
      return [data.currency, local, 'EUR'].map(code => prices.find(p => p.currency === code)).find(Boolean)
        || { currency: 'EUR', suggestedCents: data.settings.suggestedCents, membershipCents: data.settings.membershipCents };
    }
    function currencies(data, current) {
      if (!(data.prices?.length > 1) || !data.stripeAvailable) return '';
      const inherited = data.currencyInherited || current !== data.currency;
      const names = new Intl.DisplayNames(language, { type: 'currency' });
      const options = data.prices.map(({ currency }) => `<option value="${escapeHtml(currency)}"${!inherited && current === currency ? ' selected' : ''}>${escapeHtml(currency)} · ${escapeHtml(names.of(currency))}</option>`).join('');
      return `<label class="funding-currency">${word('commerce.fund.currency')}<select data-currency>
        <option value="">${word('commerce.fund.auto')}${inherited ? ' · ' + escapeHtml(current) : ''}</option>${options}</select></label>`;
    }
    const word = (key, values) => escapeHtml(t(key, values));
    const active = (state, now) => state.memberActive ?? state.memberUntil > now;
    const available = state => state.settings.donationEnabled || state.settings.membershipMode !== 'off'
      || state.membershipPortal || state.donationPortal || state.accessRequired || state.memberUntil > state.now;
    function placements(data, page, path, now) {
      const s = data.settings;
      const safe = page === 'funding' || page === 'support' || page === 'shop' || page === 'vacation'
        || page === 'privacy' || page === 'notifications' || page === 'announcements' || path.startsWith('/account/');
      const gate = !safe && data.accessRequired === true;
      const scheduled = !safe && !gate && available(data) && (s.startsAt == null || now >= s.startsAt) && (s.endsAt == null || now < s.endsAt);
      return { gate, menu: available(data) || ['personal','nonprofit'].includes(s.profile), top: scheduled && s.top, bottom: scheduled && s.bottom,
        overview: page === 'overview' && available(data) && s.overview && !gate };
    }

    let latest, received, pending, timer, page;
    function read() {
      if (!pending) pending = api('/api/funding', { fresh: true }).then(value => {
        latest = value;
        received = performance.now();
        return value;
      }).finally(() => { pending = null; });
      return pending;
    }
    function paint() {
      clearTimeout(timer);
      if (signedOut || !page) return;
      const top = $('[data-funding-top]'), bottom = $('[data-funding-bottom]');
      if (!top || !bottom || !latest) return;
      const now = latest.now + (performance.now() - received) / 1000;
      const s = latest.settings;
      const state = placements(latest, page, location.pathname, now);
      for (const item of $$('[data-funding-menu]')) item.hidden = !state.menu;
      $('#content').hidden = state.gate;
      const button = `<a class="button secondary" href="/funding">${word('page.funding')}</a>`;
      const banner = `<div class="funding-banner"><div><strong dir="auto">${escapeHtml(s.title || t('page.funding'))}</strong>${s.message ? `<p dir="auto">${escapeHtml(s.message)}</p>` : ''}</div>${button}</div>`;
      const gate = `<section class="panel funding-gate" role="status"><h2>${word('commerce.fund.required')}</h2>
        <p>${word('commerce.fund.access')}</p><div class="button-row">${button}<a href="/account/settings">${word('shell.settings')}</a><a href="/support">${word('page.support')}</a></div></section>`;
      function fill(node, html) {
        if (node._funding !== html) {
          node._funding = html;
          node.innerHTML = html;
          node.hidden = !html;
        }
      }
      fill(top, state.gate ? gate : state.top ? banner : state.overview ? `<div class="funding-shortcut">${button}</div>` : '');
      fill(bottom, state.bottom ? banner : '');
      const boundary = Math.min(...[s.startsAt, s.endsAt, latest.memberUntil].filter(at => at > now));
      timer = setTimeout(() => {
        if (document.hidden) return;
        paint();
        if (performance.now() - received >= 59000 || boundary === latest.memberUntil) refresh();
      }, Math.min(60000, Math.ceil((boundary - now) * 1000) + 10));
    }
    async function refresh() {
      try { await read(); paint(); } catch { /* Optional banners must not interrupt play during an outage. */ }
    }
    function visit(name) {
      if (!page) {
        document.addEventListener('visibilitychange', () => { if (!document.hidden && !signedOut) { paint(); refresh(); } });
        signedOutHandlers.add(() => { clearTimeout(timer); latest = null; });
      }
      page = name;
      paint();
      if (name !== 'funding' && (!latest || performance.now() - received >= 30000)) refresh();
    }
    function payment(kind, settings) {
      const donation = kind === 'donation';
      const fixed = settings.membershipCents;
      const choices = settings.suggestedCents.map(cents =>
        `<label><input required name="amount" type="radio" value="${cents}"><span>${money(cents, settings.currency)}</span></label>`).join('');
      return `<form method="post" data-funding="${kind}">
        ${donation ? `<fieldset><legend>${word('commerce.fund.choose')}</legend><div class="funding-amounts">${choices}
        ${settings.allowCustom ? `<label><input required type="radio" name="amount" value="custom"><span>${word('commerce.fund.other')}</span></label>` : ''}</div>
        ${settings.allowCustom ? `<label data-custom hidden>${word('commerce.fund.range', { currency: settings.currency })}<input type="text" name="custom" maxlength="7" inputmode="decimal" disabled required></label>` : ''}</fieldset>
        ${settings.monthlyEnabled ? `<label class="check-line"><input type="checkbox" name="monthly">${word('commerce.fund.monthly')}</label>` : ''}`
        : `<strong class="funding-price">${word('commerce.fund.rate', { price: money(fixed, settings.currency) })}</strong>`}
        <a href="/terms">${word('page.terms')}</a>
        <label class="check-line"><input type="checkbox" name="consent" required${donation ? ' disabled' : ''}><span data-consent></span></label>
        <button type="submit" disabled>${word('commerce.fund.checkout')}</button>
      </form>`;
    }
    function body(data) {
      const s = { ...data.settings, ...pricing(data) };
      const member = active(data, data.now);
      const portal = kind => `<button class="secondary" type="button" data-portal="${kind}">${word('commerce.fund.manage')}</button>`;
      const links = (s.links || []).map(({ label, url }) => {
        const to = destination(url);
        return to ? `<a class="button secondary" href="${escapeHtml(to.href)}" target="_blank" rel="noopener noreferrer"><bdi>${escapeHtml(label)}</bdi> · ${escapeHtml(to.hostname)}</a>` : '';
      }).join('');
      const profile = s.profile === 'personal' ? t('commerce.fund.personal') : s.profile === 'nonprofit' ? t('commerce.fund.nonprofit') : '';
      const result = query().get('result');
      const status = result === 'success' ? t('commerce.fund.pending') : result === 'cancel' ? t('commerce.fund.cancel') : '';
      return `<div class="funding-page">
        ${data.testMode && available(data) ? `<p class="callout">${word('commerce.fund.test')}</p>` : ''}
        ${status ? `<div role="status" class="callout">${escapeHtml(status)} <button class="link-button" data-refresh>${word('commerce.fund.refresh')}</button></div>` : ''}
        ${available(data) ? `<header class="funding-intro">${profile ? `<small>${escapeHtml(profile)}</small>` : ''}
        <h2 dir="auto">${escapeHtml(s.title || t('page.funding'))}</h2><p dir="auto">${escapeHtml(s.message || '')}</p></header>`
        : `<p>${profile ? '<strong>' + escapeHtml(profile) + '</strong> · ' : ''}${word('commerce.fund.off')}</p>`}
        ${available(data) ? currencies(data, s.currency) : ''}
        <div class="funding-options">
        ${s.membershipMode !== 'off' || member || data.membershipPortal || data.accessRequired ? `<section class="panel"><h2>${word('commerce.fund.membership')}</h2>
          ${member ? `<p class="callout">${word('commerce.fund.until', { date: shortOf(data.memberUntil) })}</p>` : ''}
          ${s.membershipMode === 'off' ? '' : `<p>${word(s.membershipMode === 'required' ? 'commerce.fund.required' : 'commerce.fund.optional')}</p>`}
          ${data.stripeAvailable && !member && s.membershipMode !== 'off' ? payment('membership', s) : ''}
          ${data.membershipPortal ? portal('membership') : ''}</section>` : ''}
        ${s.donationEnabled || data.donationPortal ? `<section class="panel"><h2>${word('commerce.fund.donate')}</h2>
          <p>${word('commerce.fund.perks')}</p>
          ${data.stripeAvailable && s.donationEnabled ? payment('donation', { ...s, monthlyEnabled: s.monthlyEnabled && !data.donationActive }) : ''}
          ${data.donationActive ? `<p>${word('commerce.fund.active')}</p>` : ''}
          ${data.donationPortal ? portal('monthly') : ''}
          ${links && s.donationEnabled ? `<div class="funding-links"><strong>${word('commerce.fund.external')}</strong>${links}</div>` : ''}</section>` : ''}
        </div>
        ${!data.stripeAvailable && available(data) ? `<p class="field-hint">${word(data.primaryAccount === false ? 'commerce.fund.primary' : 'commerce.fund.unavailable')}</p>` : ''}
        <div class="button-row"><a href="/shop?tab=history">${word('commerce.orders')}</a><a href="/support">${word('page.support')}</a><a href="/returns">${word('page.returns')}</a>
          <a href="/privacy-policy">${word('page.privacy-policy')}</a><a href="/account/settings">${word('shell.settings')}</a></div>
      </div>`;
    }
    function wire(root, data) {
      let busy = false;
      const prices = pricing(data);
      const currency = prices.currency;
      const picker = $('[data-currency]', root);
      picker?.addEventListener('change', async () => {
        if (busy) return;
        busy = true;
        picker.disabled = true;
        try {
          await api('/api/funding/currency', { method: 'PUT', body: jsonBody({ currency: picker.value || null }) });
          if (root.isConnected && !signedOut) {
            await load(root);
            $('[data-currency]', root)?.focus({ preventScroll: true });
          }
        } catch (error) {
          picker.value = data.currencyInherited ? '' : currency;
          picker.disabled = false;
          tellRefusal(error, 'funding');
        } finally { busy = false; }
      });
      async function checkout(button, portal, payload) {
        if (busy) return;
        busy = true;
        if (picker) picker.disabled = true;
        await withButtonLock(button, async () => {
          try {
            const answer = portal ? await send('/api/funding/portal', payload) : await send('/api/funding/checkout', payload);
            const address = destination(answer.url, portal ? 'portal' : 'checkout');
            if (!address) throw new Error(t('shell.error.request_refused'));
            if (root.isConnected && root.contains(button) && !signedOut) await visitDestination(address.href);
          } catch (error) { tellRefusal(error, 'funding'); }
          finally { busy = false; if (picker) picker.disabled = false; }
        });
      }
      $('[data-refresh]', root)?.addEventListener('click', () => load(root));
      for (const button of $$('[data-portal]', root)) {
        button.addEventListener('click', () => checkout(button, true, { kind: button.dataset.portal }));
      }
      for (const form of $$('form[data-funding]', root)) {
        const fields = form.elements;
        const button = $('button', form);
        const requests = orderKeys();
        function order() {
          const member = form.dataset.funding === 'membership';
          const custom = fields.amount?.value === 'custom';
          const amountCents = member ? prices.membershipCents : custom ? amount(fields.custom.value.trim()) : Number(fields.amount?.value);
          const kind = member ? 'membership' : fields.monthly?.checked ? 'monthly' : 'donation';
          return { kind, amountCents, currency };
        }
        function update() {
          const { kind, amountCents } = order();
          const field = fields.custom;
          if (field) {
            field.disabled = fields.amount.value !== 'custom';
            field.closest('label').hidden = field.disabled;
            field.setCustomValidity(!field.disabled && !amountCents ? t('commerce.fund.range', { currency }) : '');
          }
          fields.consent.disabled = !amountCents;
          $('[data-consent]', form).textContent = amountCents ? t(kind === 'donation' ? 'commerce.fund.once' : 'commerce.fund.recurring',
            { price: money(amountCents, currency) }) : t('commerce.fund.select');
          button.disabled = !amountCents || !fields.consent.checked;
        }
        form.addEventListener('input', e => {
          if (e.target !== fields.consent) fields.consent.checked = false;
          update();
        });
        form.addEventListener('submit', event => {
          event.preventDefault();
          const value = order();
          if (!fields.consent.checked || !value.amountCents || !form.reportValidity()) return;
          const { commandId } = requests.sign(value);
          const requestId = commandId.replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, '$1-$2-$3-$4-$5');
          fields.consent.checked = false;
          checkout(button, false, { ...value, requestId, consent: true }).finally(update);
          update();
        });
        update();
      }
    }

    async function load(root) {
      if (meta('staff-view')) {
        root.innerHTML = emptyState(t('shell.error.read_only_view'));
        return finish(root);
      }
      loading(root, t('gameplay.loading'));
      try {
        const data = await read();
        if (!root.isConnected || signedOut) return;
        paint();
        root.innerHTML = body(data);
        wire(root, data);
        finish(root);
      } catch (error) { failure(root, error, () => load(root)); }
    }
    return { load, visit };
  })();
