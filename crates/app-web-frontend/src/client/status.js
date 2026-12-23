  // --- Incidents: the status page, and the notice on every page of the game -----------

  const INCIDENT_TONES = { detected: 'danger', investigating: 'warn', monitoring: 'info', resolved: 'good' };
  const incidentTime = (unix) => `<time datetime="${new Date(unix * 1000).toISOString()}">${escapeHtml(formatDateTime(unix * 1000))}</time>`;

  /** Title and text are what staff wrote. The page says so and shows them as they are. */
  function incidentCard({ title, text, state, startedAtUnix, endedAtUnix }) {
    const known = Object.prototype.hasOwnProperty.call(INCIDENT_TONES, state);
    return `<li class="panel incident"><div class="panel-heading"><h3 dir="auto">${escapeHtml(title)}</h3>${known ? statusChip(t(`public.status.state.${state}`), INCIDENT_TONES[state]) : ''}</div>
      ${text ? `<p class="incident-text" dir="auto">${escapeHtml(text)}</p>` : ''}
      <p class="field-hint">${escapeHtml(t('public.status.own_words'))}</p>
      <dl class="incident-times"><div><dt>${escapeHtml(t('public.status.started'))}</dt><dd>${incidentTime(startedAtUnix)}</dd></div>${endedAtUnix ? `<div><dt>${escapeHtml(t('public.status.ended'))}</dt><dd>${incidentTime(endedAtUnix)}</dd></div>` : ''}</dl></li>`;
  }

  async function loadStatus(root) {
    loading(root, t('public.status.loading'));
    let incidents;
    try { ({ incidents } = await api('/api/status')); }
    catch (error) { return failure(root, error, () => loadStatus(root)); }
    const open = incidents.filter(({ state }) => state !== 'resolved');
    const over = incidents.filter(({ state }) => state === 'resolved');
    const part = (title, list, none) => `<section><h2>${escapeHtml(title)}</h2>${list.length ? `<ul class="incidents">${list.map(incidentCard).join('')}</ul>` : `<p>${escapeHtml(none)}</p>`}</section>`;
    root.innerHTML = `${part(t('public.status.open'), open, t('public.status.none_open'))}${part(t('public.status.over'), over, t('public.status.none_over'))}`;
    finish(root);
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
      if (!answer.ok) return;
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

