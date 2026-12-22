  const PRIVACY_CHANNELS = ['email', 'in_app', 'push', 'sms'];
  const PRIVACY_CATEGORIES = ['marketing', 'product_updates', 'gameplay_digest', 'security', 'transactional'];
  const privacyDate = (unix) => unix ? new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' }).format(new Date(Number(unix) * 1000)) : 'Not recorded';
  const privacyStatus = (status) => `<span class="status-chip privacy-status privacy-status-${escapeHtml(status)}">${escapeHtml(pretty(status))}</span>`;
  const privacyVersionConflict = (error) => error?.code === 'privacy_version_conflict' || error?.status === 409;

  async function privacyDownload(requestId) {
    const grant = await withIdentity(() => api(`/api/privacy/requests/${encodeURIComponent(requestId)}/delivery`, { method: 'POST' }), '/account/privacy');
    if (!grant) return false;
    let deliveryToken = String(grant.token || '');
    try {
      const response = await fetch(`${apiPrefix}/api/privacy/requests/${encodeURIComponent(requestId)}/download`, {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Accept': 'application/json', 'x-privacy-delivery-token': deliveryToken }
      });
      if (!response.ok) {
        const type = response.headers.get('content-type') || '';
        const payload = type.includes('application/json') ? await response.json() : null;
        const error = new Error(payload?.error || `Download failed with status ${response.status}`);
        error.code = payload?.code || 'privacy_download_failed';
        error.status = response.status;
        throw error;
      }
      const blob = await response.blob();
      const disposition = response.headers.get('content-disposition') || '';
      const match = disposition.match(/filename="([A-Za-z0-9._-]+)"/);
      const filename = match?.[1] || `universus-data-export-${requestId}.json`;
      const objectUrl = URL.createObjectURL(blob);
      try {
        const link = document.createElement('a');
        link.href = objectUrl;
        link.download = filename;
        link.rel = 'noopener';
        document.body.appendChild(link);
        link.click();
        link.remove();
      } finally {
        URL.revokeObjectURL(objectUrl);
      }
    } finally {
      deliveryToken = '';
      grant.token = '';
    }
  }

  function privacyIdempotencyKey(root, requestType) {
    root._privacyRequestKeys ||= {};
    if (!root._privacyRequestKeys[requestType]) {
      const nonce = globalThis.crypto?.randomUUID?.() || `${Date.now()}-${Math.random().toString(36).slice(2)}`;
      root._privacyRequestKeys[requestType] = `self-service-${requestType}-${nonce}`;
    }
    return root._privacyRequestKeys[requestType];
  }

  function privacyRequestMarkup(request) {
    const cooling = request.coolingOffUntilUnix && Number(request.coolingOffUntilUnix) > Date.now() / 1000;
    let exportState = '';
    if (request.requestType === 'export' && request.export) {
      exportState = request.export.expired
        ? '<p class="privacy-delivery-note is-error">The prepared export expired. Create a new export request if it is still needed.</p>'
        : request.export.ready
          ? request.export.deliveryAvailable
            ? `<div class="privacy-delivery-note"><strong>Export prepared.</strong> ${formatNumber(request.export.plaintextSize)} bytes · retained until ${escapeHtml(privacyDate(request.export.expiresAtUnix))}. <button type="button" class="secondary privacy-download-button" data-privacy-download="${escapeHtml(request.id)}">Download JSON export</button></div>`
            : `<p class="privacy-delivery-note is-error"><strong>Export prepared.</strong> Secure delivery is temporarily unavailable.</p>`
          : '<p class="privacy-delivery-note">The export is still being prepared.</p>';
    }
    return `<article class="privacy-request-card" data-request-id="${escapeHtml(request.id)}">
      <div class="panel-heading"><div><span class="eyebrow">${escapeHtml(pretty(request.requestType))} request #${escapeHtml(request.id)}</span><h3>${escapeHtml(privacyDate(request.requestedAtUnix))}</h3></div>${privacyStatus(request.status)}</div>
      <div class="privacy-badges">${request.legalHoldActive ? '<span class="status-chip war">Legal hold active</span>' : ''}${cooling ? `<span class="status-chip">Cooling off until ${escapeHtml(privacyDate(request.coolingOffUntilUnix))}</span>` : ''}<span class="status-chip">Version ${formatNumber(request.version)}</span></div>
      ${exportState}
      <button type="button" class="secondary privacy-detail-button" data-request-detail="${escapeHtml(request.id)}">View timeline and controls</button>
    </article>`;
  }

  function privacyTimelineMarkup(detail) {
    const request = detail.request;
    const timeline = detail.timeline || [];
    const cancelForm = request.cancellationAllowed ? `<form class="stacked-form privacy-cancel-form" data-request-id="${escapeHtml(request.id)}" data-request-version="${escapeHtml(request.version)}">
      <label>Type <code>CANCEL REQUEST</code> to cancel this request
        <input name="confirmation" autocomplete="off" required aria-describedby="privacy-cancel-help-${escapeHtml(request.id)}">
      </label>
      <small id="privacy-cancel-help-${escapeHtml(request.id)}">Cancellation is recorded in the immutable request timeline. Work that has already completed cannot be cancelled.</small>
      <button type="submit" class="secondary">Cancel request</button>
      <p class="form-feedback" role="status" aria-live="polite"></p>
    </form>` : '<p class="contract-note">This request can no longer be cancelled from self-service.</p>';
    return `<div class="panel-heading"><div><span class="eyebrow">Request #${escapeHtml(request.id)}</span><h2>${escapeHtml(pretty(request.requestType))} timeline</h2></div>${privacyStatus(request.status)}</div>
      ${request.legalHoldActive ? '<div class="notice-card privacy-hold" role="status"><strong>Legal hold active.</strong> Processing and cancellation are paused while the hold remains in force.</div>' : ''}
      ${request.coolingOffUntilUnix ? `<p class="contract-note">Cooling-off boundary: ${escapeHtml(privacyDate(request.coolingOffUntilUnix))}</p>` : ''}
      ${request.export?.ready ? request.export.deliveryAvailable ? '<div class="notice-card"><strong>Prepared for one-time delivery.</strong><p>Use the download control in the request list. A short-lived grant is consumed only after the encrypted artifact passes integrity verification.</p></div>' : '<div class="notice-card"><strong>Prepared, but delivery is unavailable.</strong><p>The encrypted artifact remains protected until the delivery service recovers.</p></div>' : ''}
      <ol class="privacy-timeline">${timeline.map((event) => `<li><span class="privacy-timeline-dot" aria-hidden="true"></span><div><strong>${escapeHtml(pretty(event.eventType))}: ${escapeHtml(pretty(event.toStatus))}</strong><small>${escapeHtml(privacyDate(event.createdAtUnix))} · ${escapeHtml(pretty(event.actorType))}${event.reasonCode ? ` · ${escapeHtml(pretty(event.reasonCode))}` : ''}</small></div></li>`).join('') || '<li>No lifecycle events are available.</li>'}</ol>
      ${cancelForm}`;
  }

  async function loadPrivacy(root) {
    const reload = () => loadPrivacy(root);
    loading(root, 'Loading privacy and communication controls…');
    try {
      const [requests, consentCollection, communications, { hasPassword }] = await Promise.all([
        api('/api/privacy/requests?limit=50'),
        api('/api/privacy/consents'),
        api('/api/privacy/communications'),
        api('/api/auth/oauth/links')
      ]);
      const notice = root._privacyNotice;
      root._privacyNotice = '';
      const consentByChannel = new Map((consentCollection.consents || []).filter((consent) => consent.purpose === 'marketing').map((consent) => [consent.channel, consent]));
      const communicationByKey = new Map(communications.map((item) => [`${item.channel}:${item.category}`, item]));
      root.innerHTML = `<section class="privacy-shell" aria-labelledby="privacy-heading">
        <div class="notice-card privacy-intro"><span class="eyebrow">Account privacy center</span><h2 id="privacy-heading">Your data, consent, and delivery choices</h2><p>Requests are tied to this signed-in account and universe. Essential security and transactional messages remain enabled so the account can operate safely.</p></div>
        <p class="privacy-global-feedback ${notice?.error ? 'is-error' : ''}" role="status" aria-live="polite">${notice ? escapeHtml(notice.message) : ''}</p>
        <section class="panel" aria-labelledby="privacy-actions-heading"><div class="panel-heading"><div><span class="eyebrow">Self-service requests</span><h2 id="privacy-actions-heading">Start a privacy request</h2></div></div>
          <div class="privacy-action-grid">
            <form class="privacy-action-card" data-privacy-request="export"><h3>Export my data</h3><p>Prepare an encrypted account export for short-lived, one-time JSON delivery.</p><button type="submit">Request export</button><p class="form-feedback" role="status" aria-live="polite"></p></form>
            <form class="privacy-action-card privacy-correction-card" data-privacy-request="correction"><h3>Correct my data</h3><p>Submit only the fields that need correction. Values are encrypted before the reviewed request is stored.</p><label>New username (optional)<input name="username" autocomplete="username" minlength="3" maxlength="32"></label><label>New email (optional)<input name="email" type="email" autocomplete="email" maxlength="254"></label><label>New phone in E.164 form (optional)<input name="phoneNumber" type="tel" autocomplete="tel" maxlength="16" placeholder="+441234567890"></label><label class="privacy-clear-phone"><input name="clearPhone" type="checkbox"> Remove my phone number</label><label>Type <code>APPLY MY CORRECTIONS</code><input name="confirmation" autocomplete="off" required></label><button type="submit">Submit encrypted correction</button><p class="form-feedback" role="status" aria-live="polite"></p></form>
            <form class="privacy-action-card danger-zone" data-privacy-request="restriction"><h3>Restrict my account</h3><p>Stops nonessential processing and communication and invalidates active access when applied.</p><label>Type <code>RESTRICT MY ACCOUNT</code><input name="confirmation" autocomplete="off" required></label><button type="submit" class="secondary">Request restriction</button><p class="form-feedback" role="status" aria-live="polite"></p></form>
            <form class="privacy-action-card danger-zone" data-privacy-request="erasure"><h3>Erase my account</h3><p>Starts the cooling-off, legal review, dual approval, and access-invalidation lifecycle. This is not immediate deletion.</p><label>Type <code>ERASE MY ACCOUNT</code><input name="confirmation" autocomplete="off" required></label>${hasPassword ? '<label>Your password<input name="password" type="password" autocomplete="current-password" maxlength="1024" required></label>' : ''}<button type="submit" class="secondary">Request erasure</button><p class="form-feedback" role="status" aria-live="polite"></p></form>
          </div>
        </section>
        <section class="privacy-request-layout"><article class="panel"><div class="panel-heading"><div><span class="eyebrow">Durable history</span><h2>My privacy requests</h2></div><span class="count-badge">${formatNumber(requests.length)}</span></div><div class="privacy-request-list">${requests.length ? requests.map(privacyRequestMarkup).join('') : '<div class="empty-state compact">No privacy requests have been created for this account.</div>'}</div></article><aside class="panel privacy-detail" id="privacy-request-detail" aria-live="polite"><div class="empty-state">Select a request to inspect its immutable timeline and cancellation state.</div></aside></section>
        <section class="panel" aria-labelledby="privacy-consent-heading"><div class="panel-heading"><div><span class="eyebrow">Explicit consent · ${escapeHtml(consentCollection.currentPolicyVersion)}</span><h2 id="privacy-consent-heading">Marketing consent</h2></div></div><p class="contract-note">A communication preference alone never enables marketing. Current explicit consent for the active policy is also required. A channel-specific choice overrides the account-wide choice.</p><div class="privacy-consent-grid">${PRIVACY_CHANNELS.map((channel) => { const specific = consentByChannel.get(channel); const inherited = !specific ? consentByChannel.get('all') : null; const governing = specific || inherited; const granted = governing?.status === 'granted' && governing?.policyVersion === consentCollection.currentPolicyVersion && (!governing.expiresAtUnix || Number(governing.expiresAtUnix) > Date.now() / 1000); const provenance = specific ? `Channel-specific · ${pretty(specific.status)} · version ${formatNumber(specific.version)}` : inherited ? `Inherited account-wide · ${pretty(inherited.status)}; changing this creates a channel override` : 'No channel-specific or account-wide consent recorded'; return `<label class="privacy-toggle-row"><span><strong>${escapeHtml(pretty(channel))}</strong><small>${escapeHtml(provenance)}</small></span><input type="checkbox" role="switch" data-privacy-consent="${escapeHtml(channel)}" data-version="${escapeHtml(specific?.version || 0)}" ${granted ? 'checked' : ''} aria-label="Marketing consent by ${escapeHtml(pretty(channel))}"><span class="switch-track" aria-hidden="true"></span><span class="row-feedback" role="status" aria-live="polite"></span></label>`; }).join('')}</div></section>
        <section class="panel" aria-labelledby="privacy-communications-heading"><div class="panel-heading"><div><span class="eyebrow">4 channels × 5 categories</span><h2 id="privacy-communications-heading">Communication preferences</h2></div></div><div class="privacy-channel-grid">${PRIVACY_CHANNELS.map((channel) => `<section class="privacy-channel-card"><h3>${escapeHtml(pretty(channel))}</h3><div class="privacy-preference-list">${PRIVACY_CATEGORIES.map((category) => { const item = communicationByKey.get(`${channel}:${category}`); if (!item) return ''; const explanation = item.essential ? 'Required for account operation' : item.suppressedByRestriction ? 'Paused by account restriction' : category === 'marketing' && !item.marketingConsentCurrent ? 'Explicit marketing consent also required' : item.effectiveAllowed ? 'Delivery allowed' : 'Delivery paused'; return `<label class="privacy-toggle-row ${item.essential ? 'is-essential' : ''}"><span><strong>${escapeHtml(pretty(category))}</strong><small>${escapeHtml(explanation)}</small></span><input type="checkbox" role="switch" data-privacy-communication="${escapeHtml(channel)}:${escapeHtml(category)}" data-channel="${escapeHtml(channel)}" data-category="${escapeHtml(category)}" data-version="${escapeHtml(item.version)}" ${item.enabled ? 'checked' : ''} ${item.essential ? 'disabled aria-disabled="true"' : ''} aria-label="${escapeHtml(pretty(category))} by ${escapeHtml(pretty(channel))}"><span class="switch-track" aria-hidden="true"></span><span class="status-chip ${item.effectiveAllowed ? 'ally' : ''}">${item.essential ? 'Essential' : item.effectiveAllowed ? 'Effective' : 'Paused'}</span><span class="row-feedback" role="status" aria-live="polite"></span></label>`; }).join('')}</div></section>`).join('')}</div></section>
      </section>`;

      $$('[data-privacy-request]', root).forEach((form) => form.addEventListener('submit', (event) => {
        event.preventDefault();
        const requestType = form.dataset.privacyRequest;
        const confirmation = form.elements.confirmation?.value;
        const expectedPhrase = requestType === 'restriction' ? 'RESTRICT MY ACCOUNT' : requestType === 'erasure' ? 'ERASE MY ACCOUNT' : requestType === 'correction' ? 'APPLY MY CORRECTIONS' : null;
        if (expectedPhrase && confirmation !== expectedPhrase) {
          feedback(form, `Type ${expectedPhrase} exactly to continue.`, true);
          form.elements.confirmation.focus();
          return;
        }
        let changes;
        if (requestType === 'correction') {
          const username = form.elements.username.value.trim();
          const email = form.elements.email.value.trim();
          const phoneNumber = form.elements.phoneNumber.value.trim();
          const clearPhone = form.elements.clearPhone.checked;
          if (phoneNumber && clearPhone) {
            feedback(form, 'Choose either a replacement phone number or removal, not both.', true);
            return;
          }
          changes = {
            ...(username ? { username } : {}),
            ...(email ? { email } : {}),
            ...(clearPhone ? { phoneNumber: null } : phoneNumber ? { phoneNumber } : {})
          };
          if (!Object.keys(changes).length) {
            feedback(form, 'Enter at least one correction before submitting.', true);
            return;
          }
        }
        const button = $('button[type="submit"]', form);
        withButtonLock(button, async () => {
          feedback(form, 'Recording your request…');
          try {
            const recorded = await withIdentity(() => api('/api/privacy/requests', { method: 'POST', body: jsonBody({ requestType, idempotencyKey: privacyIdempotencyKey(root, requestType), ...(confirmation ? { confirmation } : {}), ...(form.elements.password ? { password: form.elements.password.value } : {}), ...(changes ? { changes } : {}) }) }), '/account/privacy');
            if (!recorded) return feedback(form, '');
            delete root._privacyRequestKeys[requestType];
            root._privacyNotice = { message: `${pretty(requestType)} request recorded.`, error: false };
            await reload();
          } catch (error) {
            feedback(form, error.code === 'privacy_request_active' ? 'An active request of this type already exists. Review its timeline before creating another.' : error.status === 409 ? 'This request conflicts with current durable state. Review the request history and retry only if needed.' : error.message, true);
          }
        });
      }));

      $$('.privacy-download-button', root).forEach((button) => button.addEventListener('click', () => {
        const card = button.closest('.privacy-request-card');
        withButtonLock(button, async () => {
          const note = $('.privacy-delivery-note', card);
          if (note) note.classList.remove('is-error');
          try {
            if (await privacyDownload(button.dataset.privacyDownload) === false) return;
            root._privacyNotice = { message: 'Your one-time JSON export was delivered.', error: false };
          } catch (error) {
            if (note) {
              note.classList.add('is-error');
              note.insertAdjacentHTML('beforeend', `<span class="row-feedback is-error"> ${escapeHtml(error.message)}</span>`);
            }
          }
        });
      }));

      const detailTarget = $('#privacy-request-detail', root);
      $$('.privacy-detail-button', root).forEach((button) => button.addEventListener('click', async () => {
        loading(detailTarget, 'Loading immutable request timeline…');
        try {
          const detail = await api(`/api/privacy/requests/${encodeURIComponent(button.dataset.requestDetail)}`);
          detailTarget.innerHTML = privacyTimelineMarkup(detail);
          finish(detailTarget);
          const cancelForm = $('.privacy-cancel-form', detailTarget);
          cancelForm?.addEventListener('submit', (event) => {
            event.preventDefault();
            const confirmation = cancelForm.elements.confirmation.value;
            if (confirmation !== 'CANCEL REQUEST') {
              feedback(cancelForm, 'Type CANCEL REQUEST exactly to continue.', true);
              return;
            }
            withButtonLock($('button[type="submit"]', cancelForm), async () => {
              try {
                await api(`/api/privacy/requests/${encodeURIComponent(cancelForm.dataset.requestId)}/cancel`, { method: 'POST', body: jsonBody({ expectedVersion: Number(cancelForm.dataset.requestVersion), confirmation }) });
                root._privacyNotice = { message: 'Privacy request cancelled and its active worker lease invalidated.', error: false };
                await reload();
              } catch (error) {
                feedback(cancelForm, privacyVersionConflict(error) ? 'This request changed before cancellation. Refresh the timeline and try again.' : error.message, true);
              }
            });
          });
        } catch (error) { failure(detailTarget, error, () => button.click()); }
      }));

      $$('[data-privacy-consent]', root).forEach((control) => control.addEventListener('change', () => {
        const row = control.closest('.privacy-toggle-row');
        const prior = !control.checked;
        withButtonLock(control, async () => {
          try {
            await api(`/api/privacy/consents/${encodeURIComponent(control.dataset.privacyConsent)}`, { method: 'PUT', body: jsonBody({ status: control.checked ? 'granted' : 'withdrawn', policyVersion: consentCollection.currentPolicyVersion, expectedVersion: Number(control.dataset.version), confirmed: control.checked }) });
            root._privacyNotice = { message: `Marketing consent for ${pretty(control.dataset.privacyConsent)} updated.`, error: false };
            await reload();
          } catch (error) {
            control.checked = prior;
            $('.row-feedback', row).textContent = privacyVersionConflict(error) ? 'Changed elsewhere; reload and retry.' : error.message;
            $('.row-feedback', row).classList.add('is-error');
          }
        });
      }));

      $$('[data-privacy-communication]', root).forEach((control) => control.addEventListener('change', () => {
        const row = control.closest('.privacy-toggle-row');
        const prior = !control.checked;
        withButtonLock(control, async () => {
          try {
            await api(`/api/privacy/communications/${encodeURIComponent(control.dataset.channel)}/${encodeURIComponent(control.dataset.category)}`, { method: 'PUT', body: jsonBody({ enabled: control.checked, expectedVersion: Number(control.dataset.version) }) });
            root._privacyNotice = { message: `${pretty(control.dataset.category)} preference for ${pretty(control.dataset.channel)} updated.`, error: false };
            await reload();
          } catch (error) {
            control.checked = prior;
            $('.row-feedback', row).textContent = privacyVersionConflict(error) ? 'Changed elsewhere; reload and retry.' : error.message;
            $('.row-feedback', row).classList.add('is-error');
          }
        });
      }));
      finish(root);
      takeProviderResult();
    } catch (error) { failure(root, error, reload); }
  }

