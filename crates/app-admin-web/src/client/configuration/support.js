  // --- Player support -----------------------------------------------------------

  const SUPPORT_STATES = ['open', 'reviewing', 'resolved', 'declined'];
  const supportClosed = state => state === 'resolved' || state === 'declined';
  const supportState = state => wordFor('configuration.support.state', state);
  const supportKind = category => wordFor('configuration.support.kind', category);
  const LEGACY_SALES = ['withdrawal', 'refund', 'nonconformity'];
  const SUPPORT_TOPICS = {
    sales: [...LEGACY_SALES, 'payment_error', 'duplicate_charge', 'missing_delivery', 'unauthorized_charge', 'other'],
    privacy: ['access', 'correction', 'erasure', 'portability', 'restriction', 'objection', 'consent', 'other'],
    abuse: ['harassment', 'cheating', 'impersonation', 'phishing', 'spam', 'inappropriate_content', 'other'],
    suggestion: ['suggestion'], moderator_report: ['moderator_report'],
    resolution_report: ['resolution_report'], appeal: ['appeal'],
    other: ['account', 'technical', 'gameplay', 'other']
  };
  const independentReview = row => ['moderator_report', 'resolution_report', 'appeal'].includes(row.category);
  const supportGroup = row => LEGACY_SALES.includes(row.category) ? 'sales' : row.category;
  const supportSubject = row => LEGACY_SALES.includes(row.category) ? row.category : row.subject || 'other';
  const supportTopic = row => [...new Set([supportGroup(row), supportSubject(row)])].map(supportKind).join(' · ');
  const supportTitle = row => `#${row.id} · ${supportTopic(row)} · ${row.username}`;
  const supportOptions = keys => `<option value="">${escapeHtml(t('configuration.all'))}</option>` +
    keys.map(key => `<option value="${key}">${escapeHtml(supportKind(key))}</option>`).join('');

  function supportEditor(row, seen, reload) {
    let status;
    const validResponse = (state, response) => !supportClosed(state) || Boolean(response?.trim());
    return {
      title: supportTitle(row), text: independentReview(row) ? t('configuration.support.independent') : t(row.handover ? 'configuration.support.handover_note' : 'configuration.support.note'), confirm: t('configuration.support.save'),
      seen, shard: universeOf(row), seenOnShard: true, command: true, reload,
      values: { status: row.status, response: row.response || '' },
      fields: [
        { name: 'status', label: t('configuration.payments.state'), type: 'choice', options: SUPPORT_STATES.map(key => [key, supportState(key)]) },
        { name: 'response', label: t('configuration.support.answer'), type: 'area', max: 2000, rows: 6,
          hint: t('configuration.support.required'), check: text => validResponse(status?.value, text) ? '' : t('configuration.support.required') }
      ],
      wire(dialog) {
        status = $('#edit-status', dialog);
        const response = $('#edit-response', dialog);
        const sync = () => response.required = supportClosed(status.value);
        status.addEventListener('change', sync);
        sync();
      },
      preview: () => `<p class="callout">${escapeHtml(t('configuration.support.note'))}</p>`,
      request(values) {
        const response = values.response?.trim() || '';
        if (!SUPPORT_STATES.includes(values.status) || !validResponse(values.status, response)) throw new Error(t('configuration.support.required'));
        return { path: `/api/admin/support/cases/${row.id}`, body: { universeId: row.universeId, status: values.status, response } };
      }
    };
  }

  function supportOrder(row) {
    if (!row.orderId) return '';
    const label = escapeHtml(t('configuration.payments.order', { reference: '#' + row.orderId }));
    if (!can('payments:read')) return label;
    const query = new URLSearchParams({ tab: 'orders', order: row.orderId, universe: row.universeId });
    return `<a href="${escapeHtml(apiPrefix + '/payments?' + query)}">${label}</a>`;
  }

  function supportDeadline(row) {
    if (!row.dueAt) return '–';
    const overdue = !supportClosed(row.status) && row.dueAt * 1000 <= clock.now();
    return escapeHtml(when(row.dueAt)) + (overdue ? ' ' + statusChip(t('privacy.overdue'), 'danger') : '');
  }

  function handoverEvidence(entry) {
    if (!entry) return '';
    const status = entry.revokedAt ? t('configuration.support.withdrawn') : entry.valid ? t('configuration.support.consent') : t('configuration.support.invalid');
    return `<div class="callout"><strong>${escapeHtml(t('configuration.support.handover'))}</strong>
      ${statusChip(status, entry.valid ? 'good' : 'danger')}
      <p>${escapeHtml(t('configuration.support.handover_note'))}</p>
      <p>#${escapeHtml(entry.ownerId)} · ${escapeHtml(when(entry.requestedAt))} → #${escapeHtml(entry.recipientId)} · ${escapeHtml(when(entry.acceptedAt))}</p>
      <p>${escapeHtml(t('configuration.support.expires'))} ${escapeHtml(when(entry.expiresAt))}</p>
      ${entry.revokedAt ? `<p>#${escapeHtml(entry.revokedBy)} · ${escapeHtml(when(entry.revokedAt))}</p>` : ''}</div>`;
  }

  function supportDetails(row) {
    const text = value => `<bdi class="long-text">${escapeHtml(value || '–')}</bdi>`;
    return `<details class="long-text"><summary>#${row.id} · ${escapeHtml(supportTopic(row))}</summary>
      ${facts([
        [t('configuration.name'), text(row.fullName)],
        [t('admin.field.email'), text(row.confirmationEmail)],
        [t('configuration.support.contract'), text(row.contract)],
        [t('configuration.support.acknowledged'), escapeHtml(when(row.acknowledgedAt))],
        [t('configuration.support.updated'), escapeHtml(when(row.updatedAt))]
      ])}
      ${independentReview(row) ? `<p class="callout">${escapeHtml(t('configuration.support.independent'))}</p>` : ''}
      ${row.moderatorName ? `<p>${escapeHtml(t('configuration.support.moderator_name'))} · ${text(row.moderatorName)}</p>` : ''}
      ${row.relatedCaseId ? `<p>${escapeHtml(t('configuration.support.related'))} #${escapeHtml(row.relatedCaseId)}</p>` : ''}
      ${handoverEvidence(row.handover)}
      <p dir="auto">${escapeHtml(row.details || '–')}</p>
      ${row.response ? `<strong>${escapeHtml(t('configuration.support.answer'))}</strong><p dir="auto">${escapeHtml(row.response)}</p>` : ''}
    </details>`;
  }

  function supportList(target, universe, state, filters = {}) {
    if (!can('privacy:manage')) return;
    const universeId = Number(universe.id);
    const headers = universeOf({ universeId });
    const query = new URLSearchParams({ universeId });
    if (state) query.set('status', state);
    const read = async () => {
      filters.render = null;
      const result = await staffApi(`/api/admin/support/cases?${query}`, { headers });
      if (result.cases.some(row => row.universeId !== universeId || !Number.isSafeInteger(row.id))) {
        throw new Error(t('configuration.settings.unavailable'));
      }
      return result.cases;
    };
    return loadPanel(target, read, (cases, seen, refresh) => {
      const reload = () => {
        filters.render = null;
        return refresh();
      };
      filters.render = () => {
        const rows = cases.filter(row => (!filters.category || supportGroup(row) === filters.category)
          && (!filters.subject || supportSubject(row) === filters.subject));
        const title = `${t('configuration.support.title')} · ${universe.name}`;
        target.innerHTML = section(title, dataTable({
          caption: title, rows, empty: t('configuration.support.empty'), columns: [
            { label: t('privacy.request'), html: supportDetails },
            { label: t('configuration.payments.player'), html: row => buyer(row) + supportOrder(row) },
            { label: t('configuration.payments.state'), html: row => statusChip(supportState(row.status),
              ({ open: 'warn', reviewing: 'info', resolved: 'good', declined: '' })[row.status]) },
            { label: t('privacy.asked'), html: row => escapeHtml(when(row.submittedAt)) +
              (row.category === 'withdrawal' && !supportClosed(row.status)
                ? '<small>' + escapeHtml(row.emailQueued ? t('configuration.support.queued') : t('configuration.support.manual')) + '</small>'
                : '') },
            { label: t('privacy.due'), html: supportDeadline },
            { label: t('configuration.actions'), html: row => actButton('reply', row.id, t('configuration.support.edit'), supportTitle(row)) }
          ]
        }), { text: t('configuration.support.note'), action: actButton('refresh', universeId, t('configuration.refresh')) });
        wireActions(target, {
          refresh: reload,
          reply: id => {
            const row = rows.find(item => String(item.id) === id);
            if (!row || !can('privacy:manage')) return;
            return changeSomething(supportEditor(row, seen, reload));
          }
        });
      };
      filters.render();
    }, headers);
  }

  registerView('support', root => {
    if (!can('privacy:manage')) return;
    return perUniverse(root, (panel, universe) => {
      panel.innerHTML = `<div class="toolbar"><label for="support-state">${escapeHtml(t('configuration.payments.state'))}
        <select id="support-state"><option value="">${escapeHtml(t('configuration.all'))}</option>
        ${SUPPORT_STATES.map(key => `<option value="${key}">${escapeHtml(supportState(key))}</option>`).join('')}</select>
        </label>
        <label for="support-category">${escapeHtml(t('configuration.support.category'))}
          <select id="support-category">${supportOptions(Object.keys(SUPPORT_TOPICS))}</select></label>
        <label for="support-subject">${escapeHtml(t('configuration.support.subject'))}
          <select id="support-subject" disabled>${supportOptions([])}</select></label>
        </div><div data-cases></div>`;
      const filter = $('#support-state', panel);
      const category = $('#support-category', panel);
      const subject = $('#support-subject', panel);
      let filters;
      const apply = () => {
        filters.category = category.value;
        filters.subject = subject.value;
        if (filters.render) {
          filters.render();
          finish(filters.target);
        }
      };
      category.addEventListener('change', () => {
        subject.innerHTML = supportOptions(SUPPORT_TOPICS[category.value] || []);
        subject.disabled = !category.value || SUPPORT_TOPICS[category.value]?.length === 1;
        subject.value = '';
        apply();
      });
      subject.addEventListener('change', apply);
      const show = () => {
        // A late response from another scope must never populate this table.
        const target = document.createElement('div');
        $('[data-cases]', panel).replaceChildren(target);
        filters = { target, category: category.value, subject: subject.value };
        return supportList(target, universe, filter.value, filters);
      };
      filter.addEventListener('change', show);
      return show();
    });
  });
