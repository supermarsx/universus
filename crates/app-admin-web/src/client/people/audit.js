  // --- Audit log ------------------------------------------------------------------

  const localTime = (value) => value ? Math.floor(new Date(value).getTime() / 1000) : '';

  /** Fetches the search as CSV and hands it to the browser. More than 10,000 entries come in several files. */
  async function exportAudit(values) {
    const { shards } = await staffApi('/api/admin/places');
    if (shards.length < 2) return exportAuditOf(values);
    // Every shard has a log of its own, and the directory has that of the shards.
    for (const shardId of [...shards.map((shard) => shard.shardId), 'directory']) {
      if (!await exportAuditOf(values, shardId)) return;
    }
  }

  /** Resolves to whether everything was fetched. */
  async function exportAuditOf(values, shardId) {
    let from;
    let part = 1;
    const name = shardId ? `audit-${shardId}` : 'audit';
    do {
      const response = await fetch(`${apiPrefix}/api/admin/audit/export${search({ ...values, beforeId: from })}`, { credentials: 'same-origin', headers: shardOf({ shardId }) });
      if (!response.ok) {
        const refused = await response.json().catch(() => ({}));
        // A directory inside the first shard has no log of its own.
        if (shardId === 'directory' && refused.code === 'shard_unknown') return true;
        const error = requestError(response.status, refused.code, refused.error, 0, refused);
        if (STEP_CODES.has(error.code)) sessionEnded();
        throw error;
      }
      const address = URL.createObjectURL(await response.blob());
      const link = document.createElement('a');
      link.href = address;
      link.download = part > 1 ? `${name}-${part}.csv` : `${name}.csv`;
      document.body.append(link);
      link.click();
      link.remove();
      window.setTimeout(() => URL.revokeObjectURL(address), 10000);
      from = response.headers.get('x-next-before-id');
      part += 1;
      if (from && !await confirmAction({ title: t('audit.more.title'), text: t('audit.more.text', { count: 10000 * (part - 1) }), confirm: t('audit.more.confirm') })) return false;
    } while (from);
    return true;
  }

  /** How something ended, with the tone of its mark. */
  const AUDIT_RESULTS = { done: 'good', refused: 'danger', failed: 'danger', unclear: 'warn', running: '' };
  function auditResult({ result, refusal }) {
    const why = result === 'unclear' ? t('audit.result.unclear_text') : refusal ? codeText(refusal) : '';
    return `${statusChip(t(`audit.result.${result}`), AUDIT_RESULTS[result])}${why ? ` <span class="field-hint">${escapeHtml(why)}</span>` : ''}`;
  }

  registerView('audit', async (root) => {
    const bar = filterBar(['actor', 'action', 'kind', 'target', 'result', 'from', 'until'], [
      { name: 'actor', label: t('audit.actor'), attributes: 'inputmode="numeric" pattern="[0-9]*"' },
      { name: 'action', label: t('audit.action'), hint: t('audit.action.hint'), attributes: 'maxlength="100" autocapitalize="none" spellcheck="false"' },
      { name: 'kind', label: t('audit.target_type'), attributes: 'maxlength="60" autocapitalize="none" spellcheck="false"' },
      { name: 'target', label: t('audit.target_id'), attributes: 'maxlength="100"' },
      { name: 'result', label: t('audit.result'), options: [['', t('people.search.all')], ...Object.keys(AUDIT_RESULTS).map((result) => [result, t(`audit.result.${result}`)])] },
      { name: 'from', label: t('audit.from'), type: 'datetime-local' },
      { name: 'until', label: t('audit.until'), type: 'datetime-local' }
    ]);
    root.innerHTML = `${bar.html}<section class="panel"><div class="panel-heading"><h2>${say('audit.entries')}</h2>${button('export', t('audit.export'))}</div><div data-list></div></section>`;
    const form = $('form', root);
    const filter = () => {
      const { actor, action, kind, target, result, from, until } = bar.read(form);
      return { actorUserId: actor, action, targetType: kind, targetId: target, result, fromUnix: localTime(from), untilUnix: localTime(until) };
    };
    const who = (row) => {
      if (!row.actorUserId) return row.actorName ? written(row.actorName) : named('audit.source', row.source);
      return `${player(row.actorUserId, row.actorName)}${row.actorRoles.length ? `<span class="field-hint"> ${escapeHtml(row.actorRoles.map(pretty).join(', '))}</span>` : ''}`;
    };
    const hit = (row) => {
      if (!row.targetType) return nothing;
      if (['user', 'player'].includes(row.targetType) && /^\d+$/.test(row.targetId || '')) return player(Number(row.targetId));
      return `${escapeHtml(pretty(row.targetType))} ${written(row.targetId ?? '')}`;
    };
    const show = () => pagedList($('[data-list]', root), {
      label: t('audit.entries'),
      at: (row) => row.occurredAtUnix,
      load: async ({ from, limit, headers }) => listed(await staffApi(`/api/admin/audit${search({ ...filter(), beforeId: from, limit })}`, { headers }), 'entries'),
      draw: (rows) => dataTable({
        caption: t('audit.entries'), rows, empty: t('audit.none'), columns: [
          { label: t('people.when'), html: (row) => time(row.occurredAtUnix) },
          { label: t('audit.action'), html: (row) => `<code>${escapeHtml(row.action)}</code>` },
          { label: t('audit.who'), html: who },
          { label: t('audit.target'), html: hit },
          { label: t('audit.result'), html: auditResult },
          { label: t('people.reason'), html: (row) => `${row.reason ? written(row.reason) : ''}<details><summary>${say('audit.details')}</summary>${facts([[t('audit.source'), escapeHtml(named('audit.source', row.source))], [t('people.universe'), row.universeId ? escapeHtml(String(row.universeId)) : nothing], [t('audit.address'), row.clientAddress ? `<span dir="ltr">${escapeHtml(row.clientAddress)}</span>` : nothing]])}${row.before ? `<h3>${say('audit.before')}</h3>${details(row.before)}` : ''}${row.after ? `<h3>${say('audit.after')}</h3>${details(row.after)}` : ''}</details>` }
        ]
      })
    });
    bar.wire(form, show);
    wireActions(root, { export: async () => { if (validateForm(form)) await exportAudit(filter()); } });
    root.setAttribute('aria-busy', 'false');
    await show();
  });

  // --- Messages that could not be delivered ------------------------------------------

  registerView('deliveries', async (root) => {
    const bar = filterBar(['channel'], [{ name: 'channel', label: t('deliveries.channel'), options: [['', t('people.search.all')], ['email', t('deliveries.channel.email')], ['sms', t('deliveries.channel.sms')]] }]);
    root.innerHTML = `<p class="field-hint">${say('deliveries.text')}</p>${bar.html}<section class="panel"><div data-list></div></section>`;
    const form = $('form', root);
    const list = $('[data-list]', root);
    let rows = [];
    const show = () => pagedList(list, {
      label: t('deliveries.title'),
      at: (row) => row.failedAtUnix,
      load: async ({ from, limit, headers }) => listed(await staffApi(`/api/admin/deliveries/dead${search({ channel: bar.read(form).channel, beforeId: from, limit })}`, { headers }), 'messages'),
      draw: (found) => {
        rows = found;
        return dataTable({
          caption: t('deliveries.title'), rows, empty: t('deliveries.none'), columns: [
            { label: t('deliveries.message'), html: (row) => `${escapeHtml(pretty(row.template || row.category))} <small>${escapeHtml(String(row.id))}</small>` },
            { label: t('people.name'), html: (row) => player(row.userId, '', row.shardId) },
            { label: t('deliveries.channel'), value: (row) => named('deliveries.channel', row.channel) },
            { label: t('deliveries.attempts'), value: (row) => formatNumber(row.attempts), number: true },
            { label: t('people.failure'), html: (row) => row.failure ? written(pretty(row.failure)) : nothing },
            { label: t('deliveries.failed'), html: (row) => time(row.failedAtUnix) },
            { label: t('people.action'), html: (row) => row.expired ? statusChip(t('deliveries.expired')) : `${can('monitoring:write') ? button('requeue', t('deliveries.requeue'), { id: row.id, about: String(row.id) }) : nothing}${row.requeuedBefore ? ` ${statusChip(t('deliveries.again'), 'warn')}` : ''}` }
          ]
        });
      }
    });
    wireActions(list, {
      requeue: async (pressed) => {
        const row = rows.find((item) => String(item.id) === pressed.dataset.id);
        if (!await act({
          title: t('deliveries.requeue_title'), target: `${escapeHtml(pretty(row.template || row.category))} &middot; ${player(row.userId, '', row.shardId)}`, effect: t('deliveries.requeue_effect'), confirm: t('deliveries.requeue'), tone: '',
          send: ({ reason }) => staffApi(`/api/admin/deliveries/dead/${encodeURIComponent(row.id)}/requeue`, { method: 'POST', headers: shardOf(row), body: jsonBody({ universeId: row.universeId, reason }) })
        })) return;
        done(t('deliveries.requeued'));
        await show();
      }
    });
    bar.wire(form, show);
    root.setAttribute('aria-busy', 'false');
    await show();
  });
  })();

