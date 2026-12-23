  // --- Many removals of bots with one decision ----------------------------------------

  const REMOVAL_REASONS = ['bots_not_needed', 'bots_faulty', 'universe_closes'];

  /** The removals of bots on one server. With several, staff choose which. */
  async function showBotRemovals(target) {
    let servers;
    loading(target, t('watch.removals.title'));
    try { servers = await serverNames(); }
    catch (error) { return failure(target, error, () => showBotRemovals(target)); }
    const choice = serverChoice('removals-server', servers, servers[0]);
    target.innerHTML = `${choice ? `<div class="toolbar">${choice}</div>` : ''}<div data-panel></div>`;
    // A panel of its own for each choice: a late answer changes only one that is gone.
    const show = (server) => {
      const panel = document.createElement('div');
      panel.dataset.panel = '';
      $('[data-panel]', target).replaceWith(panel);
      return showBotRemovalsOf(panel, server, servers.length > 1);
    };
    $('#removals-server', target)?.addEventListener('change', (event) => show(event.target.value));
    finish(target);
    await show(servers[0]);
  }

  /**
   * The removals of bots that wait. The approval names exactly those that were
   * shown, each as it was then and with its server, and the answer says of each
   * what came of it.
   */
  async function showBotRemovalsOf(target, server, several) {
    const headers = shardOf({ shardId: server });
    const bot = (row) => player(row.userId, row.username, row.shardId);
    const names = (rows) => `<ul>${rows.map((row) => `<li>${bot(row)}</li>`).join('')}</ul>`;
    async function load(outcome = '') {
      loading(target, t('watch.removals.title'));
      let found;
      try { found = await staffApi('/api/admin/privacy/bot-removals', { headers }); }
      catch (error) { return failure(target, error, () => load(outcome)); }
      const { removals, total } = found;
      const some = total > removals.length ? `<p class="callout">${say('watch.removals.some', { shown: formatNumber(removals.length), total: formatNumber(total) })}</p>` : '';
      target.innerHTML = section(t('watch.removals.title'), `<p class="field-hint">${say('watch.removals.text')}</p>${outcome}${some}${dataTable({ caption: t('watch.removals.count', { count: total }), rows: removals, empty: t('watch.removals.none'), columns: [
        { label: t('people.name'), html: bot },
        { label: t('privacy.request'), html: (row) => pageLink(`/privacy${search({ request: Number(row.id), shard: row.shardId })}`, escapeHtml(String(row.id))) },
        { label: t('privacy.asked'), html: (row) => time(row.requestedAtUnix) }
      ] })}`, removals.length && can('privacy:manage') ? button('approve-removals', t('watch.removals.approve', { count: removals.length }), { tone: 'danger' }) : '');
      wireActions(target, {
        'approve-removals': async () => {
          const answer = await act({
            title: t('watch.removals.approve', { count: removals.length }),
            target: `${several ? `<p>${say('configuration.universes.database')}: ${escapeHtml(server)}</p>` : ''}<div class="name-list" tabindex="0" role="region" aria-label="${say('watch.removals.title')}">${names(removals)}</div>`,
            effect: t('watch.removals.effect', { count: removals.length }), confirm: t('watch.removals.approve', { count: removals.length }), reason: false,
            fields: [{ name: 'code', label: t('admin.field.reason'), required: true, hint: t('privacy.reason.hint'), options: [['', t('privacy.reason.choose')], ...REMOVAL_REASONS.map((code) => [code, named('privacy.reason', code)])] }],
            send: ({ values }) => staffApi('/api/admin/privacy/bot-removals/approval', { method: 'POST', headers, body: jsonBody({ reasonCode: values.code.value, requests: removals.map(({ shardId, id, version }) => ({ shardId, id, version })) }) })
          });
          if (!answer) return;
          const approved = t('watch.removals.approved', { count: answer.approved.length });
          notify({ tone: answer.refused.length ? 'warn' : 'good', text: approved });
          const refused = answer.refused.map(({ id, code }) => `<li>${bot(removals.find((one) => one.id === id))}: ${escapeHtml(texts[`shell.error.${code}`] ? t(`shell.error.${code}`) : pretty(code))}</li>`);
          await load(`<div class="callout" role="status" data-outcome><p>${escapeHtml(approved)}</p>${refused.length ? `<p>${say('watch.removals.refused', { count: refused.length })}</p><ul>${refused.join('')}</ul>` : ''}</div>`);
        }
      });
      finish(target);
    }
    await load();
  }

