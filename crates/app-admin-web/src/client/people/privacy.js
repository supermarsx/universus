  // --- Privacy requests --------------------------------------------------------------

  const PRIVACY_STATES = ['pending', 'cooling_off', 'in_review', 'approved', 'queued', 'processing', 'completed', 'cancelled', 'rejected', 'failed', 'blocked_legal_hold'];
  const PRIVACY_TYPES = ['export', 'correction', 'restriction', 'erasure'];
  /** The API keeps a code and no text, so that no personal data gets into the record. */
  const PRIVACY_REASONS = {
    approve: ['identity_verified', 'request_valid'],
    reject: ['identity_not_verified', 'request_unfounded', 'request_excessive', 'duplicate_request', 'legal_obligation'],
    apply_legal_hold: ['legal_claim', 'authority_request', 'fraud_investigation'],
    release_legal_hold: ['legal_hold_ended'],
    release_restriction: ['player_request', 'dispute_resolved', 'restriction_ground_ended']
  };
  const privacyState = (row) => statusChip(named('privacy.state', row.status), ['failed', 'blocked_legal_hold', 'rejected'].includes(row.status) ? 'danger' : row.status === 'completed' ? 'good' : ['cooling_off', 'in_review', 'pending'].includes(row.status) ? 'warn' : '');
  /** By when the request must be answered (PRV-018). */
  const dueDate = (row) => `${time(row.dueAtUnix)}${row.overdue ? ` ${statusChip(t('privacy.overdue'), 'danger')}` : ''}`;
  const reasonList = (kind) => ({ name: 'code', label: t('admin.field.reason'), required: true, hint: t('privacy.reason.hint'), options: [['', t('privacy.reason.choose')], ...PRIVACY_REASONS[kind].map((code) => [code, named('privacy.reason', code)])] });

  async function showPrivacyQueue(root) {
    const bar = filterBar(['status', 'type', 'user'], [
      { name: 'status', label: t('people.state'), options: [['', t('people.search.all')], ...PRIVACY_STATES.map((state) => [state, named('privacy.state', state)])] },
      { name: 'type', label: t('privacy.type'), options: [['', t('people.search.all')], ...PRIVACY_TYPES.map((type) => [type, named('privacy.type', type)])] },
      { name: 'user', label: t('privacy.user'), attributes: 'inputmode="numeric" pattern="[0-9]*"' }
    ]);
    root.innerHTML = `<p class="field-hint">${say('privacy.text')}</p>${bar.html}<section class="panel"><div data-list></div></section><div data-restriction></div><div data-removals></div>`;
    const form = $('form', root);
    const show = () => {
      const { status, type, user } = bar.read(form);
      return Promise.all([pagedList($('[data-list]', root), {
        label: t('privacy.requests'),
        at: (row) => row.requestedAtUnix,
        load: async ({ from, limit, headers }) => listed(await staffApi(`/api/admin/privacy/requests${search({ status, requestType: type, userId: user, beforeRequestId: from, limit })}`, { headers }), 'requests'),
        draw: (rows) => dataTable({
          caption: t('privacy.requests'), rows, empty: t('privacy.none'), columns: [
            { label: t('privacy.request'), html: (row) => pageLink(`/privacy${search({ request: Number(row.id), shard: row.shardId })}`, `${escapeHtml(named('privacy.type', row.requestType))} ${escapeHtml(String(row.id))}`) },
            { label: t('people.name'), html: (row) => player(row.userId, '', row.shardId) },
            { label: t('privacy.asked'), html: (row) => time(row.requestedAtUnix) },
            { label: t('privacy.due'), html: dueDate },
            { label: t('privacy.cooling_until'), html: (row) => time(row.coolingOffUntilUnix) },
            { label: t('people.state'), html: (row) => `${privacyState(row)}${row.legalHoldActive ? ` ${statusChip(t('privacy.hold'), 'danger')}` : ''}` }
          ]
        })
      }), user ? showRestriction($('[data-restriction]', root), Number(user)) : $('[data-restriction]', root).replaceChildren()]);
    };
    bar.wire(form, show);
    root.setAttribute('aria-busy', 'false');
    await Promise.all([show(), showBotRemovals($('[data-removals]', root))]);
  }

  const codeEntries = (rows) => rows.length ? `<ul class="entries">${rows.join('')}</ul>` : `<p class="muted">${say('people.history.none')}</p>`;

  async function showRestriction(target, userId) {
    const again = () => showRestriction(target, userId);
    loading(target, t('privacy.restriction'));
    let row;
    try { row = await rowApi(`/api/admin/privacy/restrictions/${userId}`); }
    catch (error) { return failure(target, error, again); }
    target.innerHTML = section(t('privacy.restriction'), `<p>${player(userId)} ${statusChip(t(row.active ? 'privacy.restriction.on' : 'privacy.restriction.off'), row.active ? 'warn' : '')} ${row.active ? time(row.restrictedAtUnix) : ''}</p>${row.active && !row.releaseAllowed ? `<p class="callout">${say('privacy.restriction.kept')}</p>` : ''}
      ${codeEntries(row.events.map((item) => `<li>${escapeHtml(named('privacy.event', item.action))} &middot; ${escapeHtml(named('privacy.reason', item.reasonCode))}<p class="field-hint">${item.actorType === 'admin' ? staff(item.actorUserId) : escapeHtml(pretty(item.actorType))} &middot; ${time(item.createdAtUnix)}</p></li>`))}`,
    row.active && row.releaseAllowed && can('privacy:manage') ? button('release-restriction', t('privacy.restriction.release')) : '');
    wireActions(target, {
      'release-restriction': async () => {
        if (!await act({
          title: t('privacy.restriction.release'), target: player(userId), effect: t('privacy.restriction.effect'), confirm: t('privacy.restriction.release'), reason: false, fields: [reasonList('release_restriction')],
          send: ({ values }) => rowApi(`/api/admin/privacy/restrictions/${userId}/release`, { method: 'POST', body: jsonBody({ reasonCode: values.code.value }) })
        })) return;
        done(t('privacy.restriction.released'));
        await again();
      }
    });
    finish(target);
  }

  /** What a decision does now, in words, or why it is not possible yet. */
  function approvalState(request, decisions) {
    const before = decisions.filter((item) => item.decision === 'approve');
    if (request.legalHoldActive) return { text: t('privacy.approve.held') };
    if (request.requestType !== 'erasure') return request.status === 'in_review' ? { open: true, text: t('privacy.approve.once') } : {};
    if (request.status === 'cooling_off') {
      return request.coolingOffUntilUnix * 1000 > Date.now()
        ? { text: t('privacy.approve.cooling', { until: formatDateTime(request.coolingOffUntilUnix * 1000) }) }
        : { open: true, text: t('privacy.approve.first') };
    }
    if (request.status !== 'in_review') return {};
    if (before.some((item) => item.adminUserId === ownId)) return { text: t('privacy.approve.other') };
    return { open: true, text: t(before.length ? 'privacy.approve.second' : 'privacy.approve.first') };
  }

  async function showPrivacyRequest(root, id) {
    async function load() {
      loading(root, t('privacy.loading'));
      let answer;
      try { [answer] = await Promise.all([rowApi(`/api/admin/privacy/requests/${id}`), knowMyself()]); }
      catch (error) { return failure(root, error, load); }
      const { request, timeline, decisions, executions } = answer;
      const approval = approvalState(request, decisions);
      const manage = can('privacy:manage') && request.userId !== ownId;
      const over = ['completed', 'cancelled', 'rejected'].includes(request.status);
      const tools = manage && !over ? [
        approval.open ? button('approve', t('privacy.approve'), { tone: request.requestType === 'erasure' ? 'danger' : '' }) : '',
        request.status === 'in_review' && !request.legalHoldActive ? button('reject', t('privacy.reject')) : '',
        request.legalHoldActive ? button('release_legal_hold', t('privacy.release_hold')) : button('apply_legal_hold', t('privacy.apply_hold'))
      ].join('') : '';
      root.innerHTML = `${back('/privacy', t('privacy.back'))}
        <section class="panel"><div class="panel-heading"><h2>${escapeHtml(named('privacy.type', request.requestType))} ${escapeHtml(String(request.id))} ${privacyState(request)}${request.legalHoldActive ? ` ${statusChip(t('privacy.hold'), 'danger')}` : ''}</h2><div class="button-row">${tools}</div></div>
          ${facts([[t('people.name'), player(request.userId)], [t('privacy.asked'), time(request.requestedAtUnix)], [t('privacy.due'), dueDate(request)], request.coolingOffUntilUnix && [t('privacy.cooling_until'), time(request.coolingOffUntilUnix)], request.completedAtUnix && [t('privacy.completed'), time(request.completedAtUnix)], request.retentionUntilUnix && [t('privacy.kept_until'), time(request.retentionUntilUnix)]])}
          ${approval.text ? `<p class="callout">${escapeHtml(approval.text)}</p>` : ''}</section>
        <div class="columns">
          ${section(t('privacy.decisions'), codeEntries(decisions.map((item) => `<li><strong>${escapeHtml(named('privacy.decision', item.decision))}</strong> &middot; ${escapeHtml(named('privacy.reason', item.reasonCode))}<p class="field-hint">${staff(item.adminUserId)} &middot; ${time(item.decidedAtUnix)}</p></li>`)))}
          ${section(t('privacy.timeline'), codeEntries(timeline.map((item) => `<li><strong>${escapeHtml(item.toStatus && item.toStatus !== item.fromStatus ? named('privacy.state', item.toStatus) : pretty(item.eventType))}</strong> &middot; ${escapeHtml(named('privacy.reason', item.reasonCode))}<p class="field-hint">${escapeHtml(pretty(item.actorType))} &middot; ${time(item.createdAtUnix)}</p></li>`)))}
          ${section(t('privacy.executions'), codeEntries(executions.map((item) => `<li><strong>${escapeHtml(pretty(item.action))}</strong>${item.fieldNames?.length ? ` &middot; ${escapeHtml(item.fieldNames.map(pretty).join(', '))}` : ''}<p class="field-hint">${item.actorUserId ? staff(item.actorUserId) : escapeHtml(pretty(item.actorType))} &middot; ${time(item.createdAtUnix)}</p></li>`)))}
        </div>`;
      const decide = (decision) => async () => {
        const erases = decision === 'approve' && request.requestType === 'erasure';
        if (!await act({
          title: t(`privacy.${decision}.title`), target: `${escapeHtml(named('privacy.type', request.requestType))} ${escapeHtml(String(request.id))} &middot; ${player(request.userId)}`,
          effect: decision === 'approve' ? approval.text : t(`privacy.${decision}.effect`), confirm: t(`privacy.${decision}.confirm`), tone: erases || decision === 'reject' ? 'danger' : '', reason: false, fields: [reasonList(decision)],
          // The version makes a second click, or a decision of somebody else, a conflict.
          send: ({ values }) => rowApi(`/api/admin/privacy/requests/${id}/decisions`, { method: 'POST', body: jsonBody({ decision, reasonCode: values.code.value, expectedVersion: request.version }) })
        })) return;
        done(t('privacy.decided'));
        await load();
      };
      wireActions(root, Object.fromEntries(['approve', 'reject', 'apply_legal_hold', 'release_legal_hold'].map((decision) => [decision, decide(decision)])));
      finish(root);
    }
    await load();
  }

  registerView('privacy', (root) => chosenId('request') ? showPrivacyRequest(root, chosenId('request')) : showPrivacyQueue(root));

