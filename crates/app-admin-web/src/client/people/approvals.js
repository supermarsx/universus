  // --- Actions that an assistant asked for ----------------------------------------

  const APPROVAL_STATES = ['waiting', 'done', 'failed', 'refused', 'stopped', 'expired'];
  const approvalChip = (row) => statusChip(named('approvals.state', row.status), row.status === 'waiting' ? 'warn' : row.status === 'done' ? 'good' : row.status === 'failed' ? 'danger' : '');
  /** Codes of a refused change have a text or are shown as words. */
  const codeText = (code) => texts[`shell.error.${code}`] ? t(`shell.error.${code}`) : pretty(code);

  /** Nobody approves their own request, so one person alone cannot approve what they ask for. */
  const aloneNote = async () => (await whatWaits()).otherApprovers === 0 ? `<p class="callout warn" data-alone>${say('approvals.alone')}</p>` : '';

  async function showApprovals(root) {
    const bar = filterBar(['status'], [{ name: 'status', label: t('people.state'), value: 'waiting', options: [...APPROVAL_STATES.map((state) => [state, named('approvals.state', state)]), ['all', t('people.search.all')]] }]);
    let alone;
    try { alone = await aloneNote(); } catch (error) { return failure(root, error, () => showApprovals(root)); }
    root.innerHTML = `<p class="field-hint">${say('approvals.text')}</p>${alone}${bar.html}<section class="panel"><div data-list></div></section>`;
    const form = $('form', root);
    const show = () => {
      const { status } = bar.read(form);
      return pagedList($('[data-list]', root), {
        label: t('approvals.title'),
        load: async ({ from, limit }) => (await staffApi(`/api/admin/mcp/approvals${search({ status: status === 'all' ? '' : status, beforeId: from, limit })}`)).approvals,
        draw: (rows) => dataTable({
          caption: t('approvals.title'), rows, empty: t('approvals.none'), columns: [
            { label: t('approvals.request'), html: (row) => pageLink(`/approvals?request=${Number(row.id)}`, `${escapeHtml(pretty(row.tool))} ${escapeHtml(String(row.id))}`) },
            { label: t('approvals.asked_by'), html: (row) => player(row.requestedBy, row.requestedByName) },
            { label: t('approvals.client'), html: (row) => row.client ? written(row.client) : nothing },
            { label: t('people.when'), html: (row) => time(row.requestedAtUnix) },
            { label: t('approvals.expires'), html: (row) => time(row.expiresAtUnix) },
            { label: t('people.state'), html: approvalChip }
          ]
        })
      });
    };
    bar.wire(form, show);
    root.setAttribute('aria-busy', 'false');
    return show();
  }

  async function showApproval(root, id) {
    async function load() {
      loading(root, t('approvals.loading'));
      let row;
      let alone = '';
      try {
        row = await staffApi(`/api/admin/mcp/approvals/${id}`);
        if (row.own && row.status === 'waiting') alone = await aloneNote();
      }
      catch (error) { return failure(root, error, load); }
      const waits = row.status === 'waiting';
      const { preview } = row;
      const hits = preview?.target ? (preview.target.playerId ? player(preview.target.playerId, preview.target.playerName) : `${escapeHtml(pretty(preview.target.kind))} ${escapeHtml(String(preview.target.id ?? ''))}`) : nothing;
      root.innerHTML = `${back('/approvals', t('approvals.back'))}
        <section class="panel"><div class="panel-heading"><h2>${escapeHtml(pretty(row.tool))} ${escapeHtml(String(row.id))} ${approvalChip(row)}</h2>${waits ? `<div class="button-row">${row.mayApprove && !row.previewError ? button('approve', t('approvals.approve'), { tone: 'danger' }) : ''}${row.mayApprove ? button('refuse', t('approvals.refuse')) : ''}</div>` : ''}</div>
          ${row.description ? `<p>${escapeHtml(row.description)}</p>` : ''}
          ${waits && row.own ? alone || `<p class="callout">${say('approvals.own')}</p>` : ''}
          ${row.previewError ? `<p class="callout warn">${say('approvals.would_fail')} ${escapeHtml(codeText(row.previewError))}</p>` : ''}
          ${facts([[t('approvals.asked_by'), player(row.requestedBy, row.requestedByName)], [t('approvals.client'), row.client ? written(row.client) : nothing], [t('approvals.permission'), `<code>${escapeHtml(row.permission)}</code>`], [t('people.universe'), row.universeId ? escapeHtml(String(row.universeId)) : nothing], [t('people.when'), time(row.requestedAtUnix)], [t('approvals.expires'), time(row.expiresAtUnix)], row.decidedAtUnix && [t('approvals.decided_by'), `${player(row.decidedBy, row.decidedByName)} ${time(row.decidedAtUnix)}`], row.outcome && [t('approvals.outcome'), escapeHtml(codeText(row.outcome))]])}
          ${row.reason ? `<h3>${say('approvals.reason')}</h3>${quote(row.reason)}` : ''}${row.decisionReason ? `<h3>${say('safety.decision')}</h3>${quote(row.decisionReason)}` : ''}
        </section>
        <div class="columns">${section(t('approvals.arguments'), `<p class="field-hint">${say('approvals.arguments.text')}</p>${details(row.arguments)}`)}
          ${preview ? section(t('approvals.preview'), `<p>${say('approvals.hits')} ${hits}</p><h3>${say('audit.before')}</h3>${details(preview.before)}<h3>${say('audit.after')}</h3>${details(preview.after)}`) : ''}</div>`;
      const about = `${escapeHtml(pretty(row.tool))} &middot; ${hits}`;
      const decide = (path, options, text) => async () => {
        let answer;
        // Somebody may have been faster: what is shown then has to change.
        try { answer = await act({ target: about, ...options, send: ({ reason }) => staffApi(`/api/admin/mcp/approvals/${id}/${path}`, { method: 'POST', body: jsonBody(options.reason === false ? {} : { reason }) }) }); }
        finally { countAgain(); }
        if (answer) done(text);
        await load();
      };
      wireActions(root, {
        approve: decide('approve', { title: t('approvals.approve_title'), effect: t('approvals.approve_effect'), confirm: t('approvals.approve'), reason: false }, t('approvals.approve_done')),
        refuse: decide('refuse', { title: t('approvals.refuse_title'), effect: t('approvals.refuse_effect'), confirm: t('approvals.refuse'), tone: '' }, t('approvals.refuse_done'))
      });
      finish(root);
    }
    await load();
  }

  registerView('approvals', (root) => chosenId('request') ? showApproval(root, chosenId('request')) : showApprovals(root));

