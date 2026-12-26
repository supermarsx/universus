  // --- Public status page and in-game reader (ACT-026) -----------------------

  const INCIDENT_TONES = { detected: 'warn', investigating: 'warn', monitoring: 'info', resolved: 'good' };
  const incidentTime = (unix) => `<time datetime="${new Date(unix * 1000).toISOString()}">${escapeHtml(formatDateTime(unix * 1000))}</time>`;

  function incidentCard({ title, text, state, startedAtUnix, endedAtUnix }, heading) {
    return `<li class="incident"><div class="incident-heading"><${heading} dir="auto">${escapeHtml(title)}</${heading}>${statusChip(t(`public.status.state.${state}`), INCIDENT_TONES[state])}</div>
      ${text ? `<p class="incident-text" dir="auto">${escapeHtml(text)}</p>` : ''}
      <p class="field-hint">${escapeHtml(t('public.status.own_words'))}</p>
      <dl class="incident-times"><div><dt>${escapeHtml(t('public.status.started'))}</dt><dd>${incidentTime(startedAtUnix)}</dd></div>${endedAtUnix ? `<div><dt>${escapeHtml(t('public.status.ended'))}</dt><dd>${incidentTime(endedAtUnix)}</dd></div>` : ''}</dl></li>`;
  }

  // The public feed contains no service list or severity. A failed check
  // tells us only that we couldn't read the feed, never that the game is down.
  function statusSnapshot(incidents, dialog) {
    if (!Array.isArray(incidents) || incidents.some(item => !item || !Object.hasOwn(INCIDENT_TONES, item.state)
      || typeof item.title !== 'string' || !Number.isFinite(item.startedAtUnix))) return null;
    const open = incidents.filter(item => item.state !== 'resolved');
    const over = incidents.filter(item => item.state === 'resolved');
    const heading = dialog ? 'h3' : 'h2';
    const part = (title, list, none) => `<section class="status-section">
      <${heading}>${escapeHtml(title)} <span class="count-badge">${formatNumber(list.length)}</span></${heading}>
      ${list.length ? `<ul class="incidents">${list.map(item => incidentCard(item, dialog ? 'h4' : 'h3')).join('')}</ul>` : `<p class="status-empty">${escapeHtml(none)}</p>`}
    </section>`;
    return {
      state: open.length ? 'degraded' : 'up',
      label: open.length ? t('public.status.disruption') : t('public.status.clear'),
      checked: serverNow() / 1000,
      html: part(t('public.status.open'), open, t('public.status.none_open')) + part(t('public.status.over'), over, t('public.status.none_over'))
    };
  }

  async function loadStatus(root) {
    const dialog = root.closest('dialog');
    root.innerHTML = `<div class="status-board">
      <div class="status-head"><div class="status-signal" role="status" aria-atomic="true"></div>
        <button type="button" class="secondary compact-button" data-refresh-status>${icon('refresh')}${escapeHtml(t('public.status.refresh'))}</button>
      </div>
      <div class="status-record"></div>
    </div>`;
    const signal = $('.status-signal', root);
    const record = $('.status-record', root);
    const button = $('[data-refresh-status]', root);
    let last = null;
    let busy = false;
    function announce(state, label, note) {
      signal.dataset.state = state;
      const symbol = { checking: 'clock', up: 'check', degraded: 'warning', unavailable: 'error' }[state];
      signal.innerHTML = `${icon(symbol)}<div><strong>${escapeHtml(label)}</strong>${note ? `<span>${note}</span>` : ''}</div>`;
    }
    async function check() {
      if (busy) return;
      busy = true;
      button.setAttribute('aria-disabled', 'true');
      button.dataset.pending = 'true';
      record.setAttribute('aria-busy', 'true');
      announce('checking', t('public.status.loading'), '');
      try {
        const result = await api('/api/status', { cache: 'no-store' });
        if (!signal.isConnected) return;
        const next = statusSnapshot(result?.incidents, dialog);
        if (!next) throw new Error(t('public.status.unavailable'));
        if (last?.html !== next.html) record.innerHTML = next.html;
        last = next;
        announce(last.state, last.label, `${escapeHtml(t('public.status.checked'))} ${incidentTime(last.checked)}`);
      } catch (error) {
        if (!signal.isConnected) return;
        const note = last ? `${escapeHtml(t('public.status.stale'))} ${incidentTime(last.checked)}` : escapeHtml(t('public.status.unknown'));
        announce('unavailable', t('public.status.unavailable'), note);
        if (!last && error.status === 429) failure(record, error, check);
      } finally {
        busy = false;
        button.removeAttribute('aria-disabled');
        delete button.dataset.pending;
        record.setAttribute('aria-busy', 'false');
        if (signal.isConnected) finish(root);
      }
    }
    button.addEventListener('click', check);
    return check();
  }
  registerView('status', loadStatus);

  /**
   * One line with a link on the pages of the game while something is wrong.
   * Without an answer the page goes on as it is: this must never be in the way.
   */
  const incidentNotice = (() => {
    const EVERY = 300000;
    async function look(place) {
      const answer = await captureApi('/api/status');
      if (!answer.ok || !Array.isArray(answer.value?.incidents)) return;
      const open = answer.value.incidents.filter(({ state }) => state !== 'resolved');
      const text = open.length ? `${escapeHtml(t('public.status.notice', { count: open.length }))} <a href="/status">${escapeHtml(t('public.status.notice_link'))}</a>` : '';
      // The same words again would be read out again.
      if (place.dataset.count === String(open.length)) return;
      place.dataset.count = String(open.length);
      place.innerHTML = text;
      place.hidden = !open.length;
    }
    function start() {
      const place = $('#incident-notice');
      if (!place) return;
      look(place);
      const timer = window.setInterval(() => { if (document.visibilityState === 'visible') look(place); }, EVERY);
      signedOutHandlers.add(() => window.clearInterval(timer));
    }
    return { start };
  })();

