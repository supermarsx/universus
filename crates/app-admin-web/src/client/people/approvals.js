  // --- Actions that an assistant asked for ----------------------------------------

  const APPROVAL_STATES = ['waiting', 'running', 'done', 'failed', 'refused', 'stopped', 'expired'];
  const approvalChip = (row) => statusChip(named('approvals.state', row.status), row.status === 'waiting' || row.status === 'running' ? 'warn' : row.status === 'done' ? 'good' : row.status === 'failed' ? 'danger' : '');
  /** Rows from several servers name theirs. A decision goes to the same one. */
  const shardOf = ({ shardId }) => shardId ? { 'X-Universus-Shard': shardId } : {};
  const missingShards = (shards) => shards.length ? `<p class="callout" role="alert">${say('configuration.shards_missing', { shards: shards.join(', ') })}</p>` : '';
  /** The server that the change belongs to, and whether it is silent now. */
  const targetServer = (row) => row.targetShardId ? `${escapeHtml(row.targetShardId)}${row.targetAnswers === false ? ` ${statusChip(t('configuration.shards.silent'), 'danger')}` : ''}` : nothing;
  /** The page of a player shows the first server. Of another one only the name is shown, because the number may be somebody else's there. */
  const person = (shardId, id, name = '') => !shardId ? player(id, name) : name ? written(name) : say('people.number', { id: String(id) });
  /** Codes of a refused change have a text or are shown as words. */
  const codeText = (code) => texts[`shell.error.${code}`] ? t(`shell.error.${code}`) : pretty(code);

  /** The decision itself uses the current permissions returned with the request. */
  const aloneNote = async () => (await whatWaits()).otherApprovers === 0 ? `<p class="callout warn" data-alone>${say('approvals.alone')}</p>` : '';

  const approvalScope = (row) => row.universeId ? t('configuration.staff.universe', { id: row.universeId }) : t('configuration.staff.everywhere');
  function approvalRight(row) {
    const key = `configuration.right.${row.permission}`;
    const name = Object.hasOwn(texts, key) ? t(key) : pretty(row.permission);
    return `${escapeHtml(name)}<span class="row-note"><code>${escapeHtml(row.permission)}</code></span>`;
  }

  // The server checks both permissions in this scope and the sole-admin exception.
  function approvalNext(row) {
    if (row.status !== 'waiting') return '';
    if (!row.mayApprove) return row.own ? t('approvals.own') : t('access.other');
    if (row.previewError || row.targetAnswers === false) return t('access.blocked');
    return row.own ? t('access.self') : t('access.decide');
  }

  async function showApprovals(root) {
    const bar = filterBar(['status'], [{ name: 'status', label: t('people.state'), value: 'waiting', options: [...APPROVAL_STATES.map((state) => [state, named('approvals.state', state)]), ['all', t('people.search.all')]] }]);
    let alone;
    try { alone = await aloneNote(); } catch (error) { return failure(root, error, () => showApprovals(root)); }
    root.innerHTML = `<p class="field-hint">${say('approvals.text')} ${say('access.policy')}</p>${alone}${bar.html}<section class="panel"><div data-list></div></section>`;
    const form = $('form', root);
    const table = (rows) => dataTable({
      caption: t('approvals.title'), rows, empty: t('approvals.none'), columns: [
        { label: t('approvals.request'), html: (row) => pageLink(`/approvals${search({ request: Number(row.id), shard: row.shardId })}`, `${escapeHtml(pretty(row.tool))} ${escapeHtml(String(row.id))}`) },
        ...(rows.some((row) => row.shardId) ? [{ label: t('approvals.server'), html: (row) => escapeHtml(row.shardId) }, { label: t('approvals.target_server'), html: targetServer }] : []),
        { label: t('approvals.permission'), html: (row) => `${approvalRight(row)}${statusChip(approvalScope(row), row.universeId ? 'info' : 'warn')}` },
        { label: t('approvals.asked_by'), html: (row) => person(row.shardId, row.requestedBy, row.requestedByName) },
        { label: t('approvals.client'), html: (row) => row.client ? written(row.client) : nothing },
        { label: t('people.when'), html: (row) => time(row.requestedAtUnix) },
        { label: t('approvals.expires'), html: (row) => time(row.expiresAtUnix) },
        { label: t('people.state'), html: (row) => `${approvalChip(row)}<span class="row-note">${escapeHtml(approvalNext(row))}</span>` }
      ]
    });
    const show = () => {
      const { status } = bar.read(form);
      const target = $('[data-list]', root);
      const read = (more, shardId) => staffApi(`/api/admin/mcp/approvals${search({ status: status === 'all' ? '' : status, ...more })}`, { headers: shardOf({ shardId }) });
      const pages = (shardId, first) => pagedList(target, {
        label: t('approvals.title'),
        load: async ({ from, limit }) => (!from && first || (await read({ beforeId: from, limit }, shardId)).approvals).map((row) => shardId ? { ...row, shardId } : row),
        draw: table
      });
      const all = async () => {
        const turn = target._turn = (target._turn || 0) + 1;
        loading(target, t('approvals.title'));
        let answer;
        try { answer = await read({ limit: PAGE_SIZE + 1 }); }
        catch (error) { if (turn === target._turn) failure(target, error, all); return undefined; }
        if (turn !== target._turn) return undefined;
        const { approvals, unavailableShards } = answer;
        if (!unavailableShards) return pages(undefined, approvals);
        // The newest of every server. Older ones are shown server by server,
        // because a number of one means nothing on another.
        const byServer = Map.groupBy(approvals, (row) => row.shardId);
        const longer = [...byServer].filter(([, rows]) => rows.length > PAGE_SIZE).map(([shardId]) => shardId);
        const rows = [...byServer.values()].flatMap((some) => some.slice(0, PAGE_SIZE)).sort((one, two) => two.requestedAtUnix - one.requestedAtUnix);
        target.innerHTML = `${missingShards(unavailableShards)}${table(rows)}${longer.length ? `<div class="button-row">${longer.map((shardId) => button('server', t('approvals.all_of_server', { server: shardId }), { id: shardId })).join('')}</div>` : ''}`;
        wireActions(target, { server: (pressed) => pages(pressed.dataset.id) });
        finish(target);
        return undefined;
      };
      return all();
    };
    bar.wire(form, show);
    root.setAttribute('aria-busy', 'false');
    return show();
  }

  async function showApproval(root, id) {
    const shardId = query().get('shard') || undefined;
    const headers = shardOf({ shardId });
    async function load() {
      loading(root, t('approvals.loading'));
      let row;
      let alone = '';
      try {
        row = await staffApi(`/api/admin/mcp/approvals/${id}`, { headers });
        if (row.own && row.status === 'waiting') alone = await aloneNote();
      }
      catch (error) { return failure(root, error, load); }
      const waits = row.status === 'waiting';
      const { preview } = row;
      const hits = preview?.target ? (preview.target.playerId ? person(shardId, preview.target.playerId, preview.target.playerName) : `${escapeHtml(pretty(preview.target.kind))} ${escapeHtml(String(preview.target.id ?? ''))}`) : nothing;
      root.innerHTML = `${back('/approvals', t('approvals.back'))}
        <section class="panel"><div class="panel-heading"><h2>${escapeHtml(pretty(row.tool))} ${escapeHtml(String(row.id))} ${approvalChip(row)}</h2>${waits ? `<div class="button-row">${row.mayApprove && !row.previewError ? button('approve', t('approvals.approve'), { tone: 'danger' }) : ''}${row.mayApprove && !row.own ? button('refuse', t('approvals.refuse')) : ''}</div>` : ''}</div>
          ${row.description ? `<p>${escapeHtml(row.description)}</p>` : ''}
          ${waits ? `<div class="callout" data-next-step><strong>${escapeHtml(approvalNext(row))}</strong><p>${say('access.policy')}</p></div>` : ''}
          ${waits && row.own && row.mayApprove ? alone : ''}
          ${row.status === 'running' ? `<p class="callout warn" data-running>${say('approvals.running')}</p>` : ''}
          ${row.previewError ? `<p class="callout warn">${say(['shard_unavailable', 'universe_moving'].includes(row.previewError) ? 'approvals.not_now' : 'approvals.would_fail')} ${escapeHtml(codeText(row.previewError))}</p>` : ''}
          ${facts([shardId && [t('approvals.server'), escapeHtml(shardId)], shardId && [t('approvals.target_server'), targetServer(row)], [t('approvals.asked_by'), person(shardId, row.requestedBy, row.requestedByName)], [t('approvals.client'), row.client ? written(row.client) : nothing], [t('approvals.permission'), approvalRight(row)], [t('configuration.staff.where'), statusChip(approvalScope(row), row.universeId ? 'info' : 'warn')], [t('people.when'), time(row.requestedAtUnix)], [t('approvals.expires'), time(row.expiresAtUnix)], row.decidedAtUnix && [t('approvals.decided_by'), `${person(shardId, row.decidedBy, row.decidedByName)} ${time(row.decidedAtUnix)}`], row.finishedAtUnix && [t('approvals.finished'), time(row.finishedAtUnix)], row.outcome && [t('approvals.outcome'), escapeHtml(codeText(row.outcome))]])}
          ${row.reason ? `<h3>${say('approvals.reason')}</h3>${quote(row.reason)}` : ''}${row.decisionReason ? `<h3>${say('safety.decision')}</h3>${quote(row.decisionReason)}` : ''}
        </section>
        <div class="columns">${section(t('approvals.arguments'), `<p class="field-hint">${say('approvals.arguments.text')}</p>${details(row.arguments)}`)}
          ${preview ? section(t('approvals.preview'), `<p>${say('approvals.hits')} ${hits}</p><h3>${say('audit.before')}</h3>${details(preview.before)}<h3>${say('audit.after')}</h3>${details(preview.after)}`) : ''}</div>`;
      const about = `${escapeHtml(pretty(row.tool))} &middot; ${hits}`;
      const decide = (path, options, text) => async () => {
        let answer;
        // Somebody may have been faster: what is shown then has to change.
        try { answer = await act({ target: about, ...options, send: ({ reason }) => staffApi(`/api/admin/mcp/approvals/${id}/${path}`, { method: 'POST', headers, body: jsonBody(options.reason === false ? {} : { reason }) }) }); }
        finally { countAgain(); }
        if (answer) done(answer.approval?.status === 'running' ? t('approvals.running') : text);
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

