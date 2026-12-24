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

  let adsInView = null;
  /** Fills the places of the page that is shown now. */
  function startAds() {
    adsInView?.disconnect();
    const slots = $$('[data-ad-slot]').filter((slot) => !slot.dataset.adStarted);
    slots.forEach((slot) => {
      slot.dataset.adStarted = 'true';
      $('[data-ad-choices]', slot).addEventListener('click', openAdChoices);
    });
    const question = $('.ad-question [data-ad-consent]');
    if (question) adConsentControl(question);
    const seen = new IntersectionObserver((entries) => {
      entries.filter((entry) => entry.isIntersecting).forEach(({ target }) => {
        seen.unobserve(target);
        fillAdSlot(target);
      });
    });
    adsInView = seen;
    slots.forEach((slot) => seen.observe(slot));
  }

  // Answered in the dialog, not in the question itself.
  document.addEventListener('universus:ad-consent', (event) => {
    $$('.ad-question').filter((question) => !question.contains(event.detail.source)).forEach((question) => question.remove());
  });

  if ($('[data-ad-slot], .ad-question')) {
    if (document.readyState === 'complete') startAds();
    else window.addEventListener('load', startAds, { once: true });
  }

  /**
   * Places for ads on a page that is shown without a new document (UIX-017).
   * The server says which; it is remembered, so that nothing moves when the page
   * is opened again. Whether there is an ad is asked anew each time.
   */
  const pageAds = (() => {
    const known = new Map();
    let shown = '';
    document.addEventListener('universus:ad-consent', () => known.clear());

    async function ask(path) {
      try {
        const response = await fetch(`/api/page-ads?path=${encodeURIComponent(path)}`, { credentials: 'same-origin', signal: AbortSignal.timeout(10000) });
        if (!response.ok || signedOut) return null;
        const places = await response.json();
        known.set(path, places);
        return places;
      } catch { return null; }
    }

    function put({ before, after, sidebar }) {
      const content = $('#content');
      content.insertAdjacentHTML('afterbegin', before);
      content.insertAdjacentHTML('beforeend', after);
      $('.frame').insertAdjacentHTML('beforeend', sidebar);
      if (before || after || sidebar) startAds();
    }

    return {
      /** The content policy of this document has no place for the frames of that page. */
      needsDocument: (path) => Boolean(known.get(path)?.framed),
      /** The places that came with the document. */
      noteFirst(path) {
        const html = (selector) => $$(selector).map((node) => node.outerHTML).join('');
        known.set(path, { before: html('#content > .ad-rankings'), after: html('#content > .ad-overview, #content > .ad-footer, #content > .ad-question'), sidebar: html('.frame > .ad-slot'), framed: false });
      },
      show(path, hasAds) {
        shown = path;
        adsInView?.disconnect();
        $$('.frame > .ad-slot').forEach((slot) => slot.remove());
        if (!hasAds) return;
        const places = known.get(path);
        if (places) put(places);
        ask(path).then((found) => {
          // Above and beside what is read already, nothing appears late.
          if (found && !places && shown === path) put({ before: '', after: found.after, sidebar: '' });
        });
      }
    };
  })();

