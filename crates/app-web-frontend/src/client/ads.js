  // --- Ads --------------------------------------------------------------------
  // Fills the places that `pages/ads.rs` put into the page, once the page has
  // loaded and a place comes into view. Whatever goes wrong, a place stays
  // empty and nothing is said: a missing ad is no problem of the player.
  // Without consent the server names no ad of a third party, and the content
  // security policy of the page allows no other host.

  /** False once the player has said no on this page. */
  let foreignAdsAllowed = true;

  /** Not `api()`, which tells the player what went wrong. Gives null instead. */
  async function adRequest(path, body, options = {}) {
    try {
      const response = await fetch(`${apiPrefix}${path}`, {
        method: 'POST', body: jsonBody(body), credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' }, signal: AbortSignal.timeout(10000), ...options
      });
      return response.ok ? (await response.json()).data : null;
    } catch {
      return null;
    }
  }

  function houseAd(ad, placement) {
    const image = /^\/api\/ads\/images\/\d+$/.test(ad.image || '')
      ? `<img src="${escapeHtml(`${apiPrefix}${ad.image}`)}" alt="${escapeHtml(ad.imageText)}">` : '';
    const link = document.createElement('a');
    link.className = 'ad-link';
    link.href = ad.linkUrl;
    link.target = '_blank';
    link.rel = 'noopener noreferrer sponsored';
    link.innerHTML = `${image}<span class="ad-words" lang="${escapeHtml(ad.language)}"><strong>${escapeHtml(ad.title)}</strong>${ad.body ? `<span>${escapeHtml(ad.body)}</span>` : ''}<span class="ad-action">${escapeHtml(ad.action)}</span></span><span class="sr-only">${escapeHtml(t('ads.new_tab'))}</span>`;
    $('img', link)?.addEventListener('error', (event) => event.target.remove());
    // Only that somebody clicked, not who.
    const count = (event) => {
      if (event.button < 2) adRequest('/api/ads/clicks', { campaign: ad.campaign, placement, view: ad.view }, { keepalive: true });
    };
    link.addEventListener('click', count);
    link.addEventListener('auxclick', count);
    return [link];
  }

  /**
   * The frame has an origin of its own that is nobody's (no
   * `allow-same-origin`), so it reads nothing of this site, and it cannot take
   * the player to another page (no `allow-top-navigation`).
   */
  async function networkAd(ad, placement) {
    const address = new URL(ad.frameUrl);
    if (address.protocol !== 'https:' || address.host === window.location.host) return null;
    // A blocked or dead host would otherwise show the browser's error page.
    await fetch(address.origin, {
      method: 'HEAD', mode: 'no-cors', credentials: 'omit', referrerPolicy: 'no-referrer', signal: AbortSignal.timeout(5000)
    });
    if (!foreignAdsAllowed) return null;
    const frame = document.createElement('iframe');
    frame.setAttribute('sandbox', 'allow-scripts allow-popups allow-popups-to-escape-sandbox');
    frame.referrerPolicy = 'no-referrer';
    // Without the cookies of earlier visits, where the browser knows this.
    frame.credentialless = true;
    frame.title = t('ads.frame', { network: ad.network });
    frame.src = address.href;
    const end = document.createElement('span');
    end.id = `after-ad-${placement}`;
    end.tabIndex = -1;
    const skip = document.createElement('a');
    skip.className = 'ad-skip';
    skip.href = `#${end.id}`;
    skip.textContent = t('ads.skip');
    return [skip, frame, end];
  }

  async function fillAdSlot(slot) {
    const { adSlot: placement, adPage: page, adLanguage: language } = slot.dataset;
    const ad = await adRequest('/api/ads/slots', { page, placement, language });
    let nodes = null;
    try {
      if (ad?.kind === 'house' && String(ad.linkUrl).startsWith('https://')) nodes = houseAd(ad, placement);
      if (ad?.kind === 'network' && foreignAdsAllowed) nodes = await networkAd(ad, placement);
    } catch { /* The host does not answer, or something blocks it. */ }
    slot.classList.toggle('is-empty', !nodes);
    if (nodes) $('[data-ad-box]', slot).replaceChildren(...nodes);
  }

  function stopForeignAds() {
    foreignAdsAllowed = false;
    $$('[data-ad-slot]').filter((slot) => $('iframe', slot)).forEach((slot) => {
      $('[data-ad-box]', slot).replaceChildren();
      slot.classList.add('is-empty');
    });
  }

  /**
   * Shows in `target` what the player answered about ads of third parties, and
   * lets them change it. Also for the privacy page of the account.
   */
  async function adConsentControl(target) {
    const show = (consent, message = '') => {
      const isOpen = consent.thirdPartyEnabled && !consent.adFree;
      const allowed = consent.status === 'granted';
      const state = consent.adFree ? t('ads.consent.ad_free')
        : !consent.thirdPartyEnabled ? t('ads.consent.off')
        : allowed ? t('ads.consent.granted', { date: formatDateTime(consent.answeredAt * 1000) })
        : consent.status === 'refused' ? t('ads.consent.refused') : t('ads.consent.none');
      const companies = consent.networks.map((network) => `<li>${escapeHtml(t('ads.consent.company', { name: network.name, hosts: network.hosts.join(', ') }))} <a href="${escapeHtml(network.privacyUrl)}" target="_blank" rel="noopener noreferrer">${escapeHtml(t('ads.consent.privacy'))}<span class="sr-only"> ${escapeHtml(network.name)}. ${escapeHtml(t('ads.new_tab'))}</span></a></li>`).join('');
      const asked = companies
        ? `<p>${escapeHtml(t('ads.consent.what'))}</p><div><h3>${escapeHtml(t('ads.consent.companies'))}</h3><ul>${companies}</ul></div>`
        : `<p>${escapeHtml(t('ads.consent.no_companies'))}</p>`;
      // Both answers are one press away and look the same.
      const answer = (allow, text) => `<button type="button" class="secondary" data-ad-allow="${allow}">${escapeHtml(text)}</button>`;
      const buttons = [
        allowed ? answer(false, t('ads.consent.withdraw')) : '',
        isOpen && consent.status === 'none' ? answer(false, t('ads.consent.refuse')) : '',
        isOpen && !allowed ? answer(true, t('ads.consent.allow', { age: consent.adultAge })) : ''
      ].join('');
      target.innerHTML = `<div class="ad-consent">${isOpen || allowed ? `${asked}<p>${escapeHtml(t('ads.consent.where'))}</p>` : ''}<p>${escapeHtml(state)}</p><div class="button-row">${buttons}</div><p class="form-feedback" role="status" tabindex="-1"></p></div>`;
      const status = $('[role="status"]', target);
      status.textContent = message;
      if (message) status.focus({ preventScroll: true });
      $$('[data-ad-allow]', target).forEach((button) => button.addEventListener('click', () => withButtonLock(button, async () => {
        const allow = button.dataset.adAllow === 'true';
        // Stops at once, also if the answer cannot be saved.
        if (!allow) stopForeignAds();
        try {
          const saved = await api('/api/privacy/advertising', {
            method: 'PUT',
            body: jsonBody(allow ? { allow, version: consent.version, adultAge: consent.adultAge } : { allow })
          });
          show(saved, t(allow ? 'ads.consent.saved_allowed' : 'ads.consent.saved_refused'));
          document.dispatchEvent(new CustomEvent('universus:ad-consent', { detail: { source: target } }));
        } catch (error) {
          if (error.code === 'consent_changed') return load(t('ads.consent.changed'));
          status.classList.add('is-error');
          status.textContent = error.message;
        }
      })));
    };
    const load = async (message = '') => {
      try { show(await api('/api/privacy/advertising'), message); }
      catch (error) { failure(target, error, load); }
    };
    await load();
  }

  /** What stands behind "Ad choices" at every ad. */
  function openAdChoices() {
    const dialog = document.createElement('dialog');
    dialog.setAttribute('aria-labelledby', 'ad-choices-title');
    dialog.innerHTML = `<div class="dialog-heading"><h2 id="ad-choices-title">${escapeHtml(t('ads.choices'))}</h2><button type="button" class="tool" data-close aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></div><p>${escapeHtml(t('ads.why'))}</p><div data-ad-consent></div><p><a href="/shop">${escapeHtml(t('ads.remove'))}</a></p>`;
    document.body.append(dialog);
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    openDialog(dialog);
    adConsentControl($('[data-ad-consent]', dialog));
  }

  function startAds() {
    const slots = $$('[data-ad-slot]');
    slots.forEach((slot) => $('[data-ad-choices]', slot).addEventListener('click', openAdChoices));
    const question = $('.ad-question');
    if (question) {
      adConsentControl($('[data-ad-consent]', question));
      // Answered in the dialog meanwhile.
      document.addEventListener('universus:ad-consent', (event) => {
        if (!question.contains(event.detail.source)) question.remove();
      });
    }
    const seen = new IntersectionObserver((entries) => {
      entries.filter((entry) => entry.isIntersecting).forEach(({ target }) => {
        seen.unobserve(target);
        fillAdSlot(target);
      });
    });
    slots.forEach((slot) => seen.observe(slot));
  }

  if ($('[data-ad-slot], .ad-question')) {
    if (document.readyState === 'complete') startAds();
    else window.addEventListener('load', startAds, { once: true });
  }

