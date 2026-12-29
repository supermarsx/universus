  // --- Anti-cheat: cases, evidence, trials ---------------------------------------

  const ruleName = (key) => named('safety.rule', key);
  const severity = (level) => statusChip(t('safety.severity', { level: String(level) }), level >= 4 ? 'danger' : level >= 3 ? 'warn' : '');
  const verdict = (finding) => finding.verdict ? statusChip(named('safety.verdict', finding.verdict), finding.verdict === 'confirmed' ? 'danger' : 'good') : statusChip(t('safety.verdict.open'), 'warn');

  async function showAnticheat(root) {
    const part = query().get('list') || 'cases';
    const lists = { cases: t('safety.ac.cases'), notes: t('safety.ac.notes'), trials: t('safety.ac.trials'), rules: t('safety.ac.rules') };
    const current = lists[part] ? part : 'cases';
    const nav = `<nav class="subnav" aria-label="${escapeHtml(t('safety.ac.lists'))}"><ul>${Object.entries(lists).map(([key, text]) => `<li><a href="${escapeHtml(`${apiPrefix}/anticheat${key === 'cases' ? '' : `?list=${key}`}`)}"${key === current ? ' aria-current="page"' : ''}>${escapeHtml(text)}</a></li>`).join('')}</ul></nav>`;
    const bar = current === 'cases'
      ? filterBar(['status'], [{ name: 'status', label: t('safety.filter.status'), value: 'open', options: [['open', t('safety.status.open')], ['closed', t('safety.status.closed')], ['all', t('people.search.all')]] }])
      : null;
    root.innerHTML = `${nav}${bar ? bar.html : `<p class="field-hint">${say(`safety.ac.${current}_text`)}</p>`}<section class="panel"><div data-list></div></section>`;
    const list = $('[data-list]', root);
    const ofFindings = (path, name) => pagedList(list, {
      label: lists[current],
      at: (row) => row.foundAtUnix,
      load: async ({ from, limit, headers }) => listed(await staffApi(`/api/admin/anticheat/${path}${search({ beforeId: from, limit })}`, { headers }), name),
      draw: (rows) => dataTable({
        caption: lists[current], rows, empty: t('safety.ac.none'), columns: [
          { label: t('safety.rule'), html: (row) => `${escapeHtml(ruleName(row.ruleKey))} ${severity(row.severity)}` },
          { label: t('people.name'), html: (row) => player(row.userId, row.username, row.shardId) },
          { label: t('safety.other'), html: (row) => player(row.otherId, row.otherName, row.shardId) },
          { label: t('safety.would'), value: (row) => named('safety.action', row.action) },
          { label: t('safety.found'), html: (row) => time(row.foundAtUnix) },
          { label: t('people.evidence'), html: (row) => `<details><summary>${say('people.show')}</summary>${details(row.evidence)}</details>` }
        ]
      })
    });
    const show = () => {
      if (current === 'notes') return ofFindings('notes', 'notes');
      if (current === 'trials') return ofFindings('trials', 'trials');
      if (current === 'rules') return showRules(list);
      const { status } = bar.read($('form', root));
      return pagedList(list, {
        label: lists.cases,
        at: (row) => row.lastFoundAtUnix,
        load: async ({ from, limit, headers }) => listed(await staffApi(`/api/admin/anticheat/cases${search({ status: status === 'all' ? '' : status, beforeId: from, limit })}`, { headers }), 'cases'),
        draw: (rows) => dataTable({
          caption: lists.cases, rows, empty: t('safety.ac.cases_none'), columns: [
            { label: t('safety.case'), html: (row) => caseLink({ ...row, subjectKind: 'anticheat' }) },
            { label: t('safety.accused'), html: (row) => `${player(row.accusedId, row.accusedName, row.shardId)}${row.isBanned ? ` ${statusChip(t('people.banned'), 'danger')}` : ''}` },
            { label: t('safety.findings'), value: (row) => formatNumber(row.findings), number: true },
            { label: t('safety.highest'), html: (row) => row.highestSeverity ? severity(row.highestSeverity) : nothing },
            { label: t('safety.rules'), value: (row) => row.rules.map(ruleName).join(', ') },
            { label: t('safety.last_found'), html: (row) => time(row.lastFoundAtUnix) },
            { label: t('people.state'), html: (row) => `${caseState(row)}${row.banWaiting ? ` ${statusChip(t('safety.ban_waiting'), 'danger')}` : ''}${row.reviewsBan ? ` ${statusChip(t('safety.reviews_ban'), 'warn')}` : ''}` }
          ]
        })
      });
    };
    if (bar) bar.wire($('form', root), show);
    root.setAttribute('aria-busy', 'false');
    await show();
  }

  async function showRules(list) {
    loading(list, t('safety.ac.rules'));
    let answer;
    try { answer = await staffApi('/api/admin/anticheat/rules'); }
    catch (error) { return failure(list, error, () => showRules(list)); }
    const about = answer.opinions || {};
    list.innerHTML = `<div class="panel-heading"><h2>${say('configuration.settings.global')}</h2>
      <a class="button secondary" href="${escapeHtml(apiPrefix)}/anticheat-rules?tab=rules">${say('configuration.anticheat.scope')}</a>
    </div><p>${say(`safety.opinions.${about.state === 'on' ? 'on' : about.state === 'misconfigured' ? 'misconfigured' : 'off'}`, { provider: about.provider || '', model: about.model || '', count: formatNumber(about.dailyLimit) })}</p>${dataTable({
      caption: t('safety.ac.rules'), rows: answer.rules, empty: t('safety.ac.none'), columns: [
        { label: t('safety.rule'), html: ({ rule }) => escapeHtml(ruleName(rule.key)) },
        { label: t('safety.mode'), html: ({ rule, isValid }) => isValid ? escapeHtml(named('safety.mode', rule.mode)) : statusChip(t('safety.mode.broken'), 'danger') },
        { label: t('safety.would'), value: ({ rule }) => named('safety.action', rule.action) },
        { label: t('safety.severity.label'), value: ({ rule }) => String(rule.severity), number: true },
        { label: t('safety.strong'), value: ({ rule }) => t(rule.strongEvidence ? 'people.yes' : 'people.no') },
        { label: t('safety.window'), value: ({ rule }) => formatDuration(rule.windowHours * 3600) },
        { label: t('safety.version'), value: ({ rule }) => String(rule.version), number: true }
      ]
    })}`;
    finish(list);
  }

  /**
   * What a finding means, in the language of the reader. The service writes one
   * English sentence with the figures, which stays readable below.
   */
  function explained(ruleKey, { explanation, ...facts }) {
    if (!explanation) return '';
    if (document.documentElement.lang.startsWith('en')) return `<p>${escapeHtml(explanation)}</p>`;
    const kind = facts.throughPlayerId ? '_chain' : facts.feeders ? '_feeders' : '';
    const key = `safety.explain.${ruleKey}${kind}`;
    return `${texts[key] ? `<p>${escapeHtml(t(key))}</p>` : ''}<details><summary>${say('safety.explain.original')}</summary><p lang="en">${escapeHtml(explanation)}</p></details>`;
  }

  function findingCard(row, item) {
    const facts = { ...item.evidence };
    delete facts.explanation;
    // Codes of the rule, not something that somebody wrote.
    if (facts.level) facts.level = pretty(facts.level);
    if (Array.isArray(facts.signs)) facts.signs = facts.signs.map(pretty);
    const judge = row.status === 'open' && !item.isTrial && can('reports:write') && item.otherId !== ownId && row.accusedId !== ownId;
    return `<li class="finding"><p><strong>${escapeHtml(ruleName(item.ruleKey))}</strong> ${severity(item.severity)} ${verdict(item)}${item.isStrong ? ` ${statusChip(t('safety.strong_evidence'))}` : ''}${item.isTrial ? ` ${statusChip(t('safety.trial'))}` : ''}</p>
      <p class="field-hint">${time(item.foundAtUnix)} &middot; ${say('safety.rule_version', { version: String(item.ruleVersion) })} &middot; ${escapeHtml(named('safety.action', item.action))}${item.otherId ? ` &middot; ${say('safety.other')}: ${player(item.otherId, item.otherName)}` : ''}</p>
      ${explained(item.ruleKey, item.evidence || {})}<div class="evidence">${details(facts)}</div>
      ${item.verdictReason ? `${quote(item.verdictReason)}<p class="field-hint">${staff(item.judgedBy)} &middot; ${time(item.judgedAtUnix)}</p>` : ''}
      ${item.confirmingBans && item.verdict !== 'confirmed' ? `<p class="callout warn">${say(can('user:ban') ? 'safety.confirm.bans' : 'safety.confirm.asks')}</p>` : ''}
      ${judge ? `<div class="button-row">${item.verdict === 'confirmed' ? '' : button('confirm', t('safety.confirm'), { id: item.id, about: ruleName(item.ruleKey), tone: 'danger' })}${item.verdict === 'dismissed' ? '' : button('dismiss', t('safety.dismiss'), { id: item.id, about: ruleName(item.ruleKey) })}</div>` : ''}</li>`;
  }

  /**
   * Says whether a finding was a breach. If confirming it is enough for a ban,
   * the dialog says so before, and whoever may ban chooses whether it follows.
   */
  async function judge(row, item, confirmed) {
    const bans = confirmed && item.confirmingBans;
    const mayBan = bans && can('user:ban');
    const answer = await act({
      title: t(confirmed ? 'safety.confirm.title' : 'safety.dismiss.title'),
      target: `${player(row.accusedId, row.accusedName)} &middot; ${escapeHtml(ruleName(item.ruleKey))}`,
      fields: mayBan ? [{ name: 'ban', label: t('safety.confirm.and_ban'), type: 'checkbox' }] : [],
      effect: (form) => {
        if (!confirmed) return t('safety.dismiss.effect');
        if (!bans) return t('safety.confirm.effect');
        if (!mayBan) return t('safety.confirm.asks');
        return t(form.elements.ban.checked ? 'safety.confirm.bans' : 'safety.confirm.waits');
      },
      confirm: t(confirmed ? 'safety.confirm' : 'safety.dismiss'), tone: confirmed ? 'danger' : '',
      send: async ({ values, commandId, reason }) => {
        const andBan = Boolean(mayBan && values.ban.checked);
        if (andBan && (await staffApi('/api/admin/session')).stepUpNeeded && !await stepUp()) throw new Error(t('admin.step_up.cancelled'));
        return rowApi(`/api/admin/anticheat/findings/${Number(item.id)}/judgement`, { method: 'POST', body: jsonBody({ commandId, reason, confirmed, ...(andBan ? { andBan } : {}) }) });
      }
    });
    if (!answer) return false;
    done(t(answer.ban === 'follows' ? 'safety.judged.follows' : answer.ban === 'waits' ? 'safety.judged.waits' : 'safety.judged'));
    return true;
  }

  const appealCard = (item) => `<li>${item.text ? quote(item.text) : `<p class="muted">${say('safety.appeal.erased')}</p>`}<p class="field-hint">${time(item.filedAtUnix)} ${statusChip(named('safety.appeal', item.status), item.status === 'open' ? 'warn' : item.status === 'accepted' ? 'good' : '')}</p>${item.decisionReason ? `${quote(item.decisionReason)}<p class="field-hint">${staff(item.decidedBy)} &middot; ${time(item.decidedAtUnix)}</p>` : ''}</li>`;

  const opinionCard = (item) => `<li class="opinion"><p>${statusChip(t('safety.opinion.label'), 'warn')} ${item.state === 'done' ? `<strong>${say('safety.opinion.score', { score: String(item.score) })}</strong>` : statusChip(named('safety.opinion', item.state), item.state === 'failed' ? 'danger' : '')}</p>
    ${item.opinion ? quote(item.opinion) : ''}${item.error ? `<p>${escapeHtml(requestError(503, item.error).message)}</p>` : ''}
    <p class="field-hint">${escapeHtml([item.provider, item.model].filter(Boolean).join(' '))} &middot; ${say('safety.opinion.asked')} ${staff(item.requestedBy)} &middot; ${time(item.requestedAtUnix)}</p>
    ${item.factsSent ? `<details><summary>${say('safety.opinion.sent')}</summary>${details(item.factsSent)}</details>` : ''}</li>`;

  async function showAnticheatCase(root, id) {
    async function load() {
      loading(root, t('safety.case.loading'));
      let row;
      try { [row] = await Promise.all([rowApi(`/api/admin/anticheat/cases/${id}`), knowMyself()]); }
      catch (error) { return failure(root, error, load); }
      const list = (items, draw, none) => items?.length ? `<ul class="entries">${items.map(draw).join('')}</ul>` : `<p class="muted">${say(none)}</p>`;
      const release = row.banWaiting && can('user:ban') && row.accusedId !== ownId;
      root.innerHTML = `${back('/anticheat', t('safety.ac.back'))}
        <section class="panel"><div class="panel-heading"><h2>${say('people.case', { id: String(row.id) })} ${caseState(row)}</h2><div class="button-row">${caseTools(row)}</div></div>
          ${facts([[t('safety.accused'), player(row.accusedId, row.accusedName)], [t('people.universe'), escapeHtml(String(row.universeId))], [t('safety.opened'), time(row.timeline.find((item) => item.event === 'case_opened')?.atUnix)], [t('safety.assigned'), row.assignedTo ? staff(row.assignedTo) : say('safety.nobody')]])}
          ${row.banWaiting ? `<div class="callout warn"><p>${say(release ? 'safety.ban_waiting.release' : 'safety.ban_waiting.other')}</p>${release ? button('release-ban', t('safety.ban_waiting.confirm'), { tone: 'danger' }) : ''}</div>` : ''}
          ${row.status === 'open' && row.bans.some((ban) => ban.reviewAskedAtUnix && !ban.liftedAtUnix) ? `<p class="callout warn">${say('safety.reviews_ban.text')}</p>` : ''}
          ${decisionOf(row)}${sanctions(row) ? `<div class="button-row sanctions">${sanctions(row)}</div><p class="field-hint">${say('safety.sanction.hint')}</p>` : ''}
        </section>
        ${section(t('safety.findings'), row.findings.length ? `<ul class="entries">${row.findings.map((item) => findingCard(row, item)).join('')}</ul>` : emptyState(t('safety.ac.none')))}
        <div class="columns">
          ${section(t('safety.linked'), `<p class="field-hint">${say('safety.linked.text')}</p>${list(row.linkedAccounts, (item) => `<li>${player(item.userId, item.username)} ${item.isBanned ? statusChip(t('people.banned'), 'danger') : ''}<p class="field-hint">${escapeHtml(item.rules.map(ruleName).join(', '))}</p></li>`, 'safety.linked.none')}`)}
          ${section(t('safety.timeline'), `<ol class="entries timeline">${row.timeline.map((item) => `<li>${escapeHtml(named('safety.event', item.event))} <span class="field-hint">${time(item.atUnix)}</span></li>`).join('')}</ol>`)}
          ${section(t('people.history.bans'), list(row.bans, (item) => `<li>${banHistory({ ...item, by: item.issuedBy, endedAtUnix: item.liftedAtUnix, caseId: null })}</li>`, 'people.history.none'))}
          ${section(t('safety.appeals'), list(row.appeals, appealCard, 'safety.appeals.none'))}
          ${section(t('safety.earlier'), list(row.earlierCases, (item) => `<li>${caseLink(item)} ${escapeHtml(named('safety.kind', item.subjectKind))} ${caseState(item)}${item.decisionReason ? quote(item.decisionReason) : ''}</li>`, 'safety.earlier.none'))}
          ${row.playerNotes ? section(t('safety.ac.notes'), list(row.playerNotes, (item) => findingCard({ ...row, status: 'closed' }, item), 'safety.ac.none')) : ''}
          ${section(t('safety.notes'), notesOf(row.notes))}
        </div>
        ${section(t('safety.opinions'), `<p class="field-hint">${say('safety.opinions.text')}</p>${list(row.opinions, opinionCard, 'safety.opinions.none')}`, row.status === 'open' && can('reports:write') ? button('opinion', t('safety.opinions.ask')) : '')}`;
      wireActions(root, {
        ...caseActions({ ...row, subjectKind: 'anticheat' }, load),
        confirm: async (pressed) => { if (await judge(row, row.findings.find((item) => String(item.id) === pressed.dataset.id), true)) await load(); },
        dismiss: async (pressed) => { if (await judge(row, row.findings.find((item) => String(item.id) === pressed.dataset.id), false)) await load(); },
        'release-ban': async () => {
          if (await change(`/api/admin/anticheat/cases/${id}/ban`, { title: t('safety.ban_waiting.title'), target: player(row.accusedId, row.accusedName), effect: t('safety.ban_waiting.effect'), confirm: t('safety.ban_waiting.confirm') })) { done(t('safety.judged.follows')); await load(); }
        },
        opinion: async () => {
          const asked = await act({
            title: t('safety.opinions.ask'), target: player(row.accusedId, row.accusedName), effect: t('safety.opinions.effect'), confirm: t('safety.opinions.send'), tone: '', reason: false,
            fields: [{ name: 'appeal', label: t('safety.opinions.with_appeal'), type: 'checkbox' }],
            // The model may take longer than the site waits. The server goes on.
            send: async ({ values }) => {
              try { return await rowApi(`/api/admin/anticheat/cases/${id}/opinion`, { method: 'POST', body: jsonBody({ includeAppeal: values.appeal.checked }) }); }
              catch (error) { if (error.code === 'timeout_change') return { late: true }; throw error; }
            }
          });
          if (!asked) return;
          done(t(asked.late ? 'safety.opinions.late' : 'safety.opinions.arrived'));
          await load();
        }
      });
      finish(root);
    }
    await load();
  }

  registerView('anticheat', (root) => chosenId('case') ? showAnticheatCase(root, chosenId('case')) : showAnticheat(root));

  // --- Appeals against bans ---------------------------------------------------------

  registerView('appeals', async (root) => {
    try { await knowMyself(); } catch (error) { return failure(root, error); }
    const bar = filterBar(['status'], [{ name: 'status', label: t('safety.filter.status'), value: 'open', options: [['open', t('safety.appeal.open')], ['accepted', t('safety.appeal.accepted')], ['rejected', t('safety.appeal.rejected')], ['all', t('people.search.all')]] }]);
    root.innerHTML = `${bar.html}<div data-list></div>`;
    const form = $('form', root);
    const list = $('[data-list]', root);
    let rows = [];
    const card = (row) => {
      const { ban } = row;
      // Whoever banned does not decide about it. The server refuses that too.
      const own = ban.issuedBy === ownId;
      const decide = row.status === 'open' && can('user:ban') && row.userId !== ownId;
      return `<article class="panel appeal"><div class="panel-heading"><h2>${player(row.userId, row.username, row.shardId)} ${statusChip(named('safety.appeal', row.status), row.status === 'open' ? 'warn' : row.status === 'accepted' ? 'good' : '')}</h2><span class="field-hint">${time(row.filedAtUnix)}</span></div>
        <div class="columns"><div><h3>${say('safety.appeal.says')}</h3>${row.text ? quote(row.text) : `<p class="muted">${say('safety.appeal.erased')}</p>`}</div>
        <div><h3>${say('safety.appeal.ban')}</h3>${quote(ban.reason)}<p class="field-hint">${ban.rule ? say('people.by_rule', { rule: ruleName(ban.rule), version: String(ban.ruleVersion ?? '') }) : `${say('people.by')} ${staff(ban.issuedBy)}`} &middot; ${time(ban.startedAtUnix)} &middot; ${ban.endsAtUnix ? `${say('people.until')} ${time(ban.endsAtUnix)}` : say('people.lasts.for_good')} ${ban.isActive ? '' : statusChip(t('people.ban.ended'))}</p></div></div>
        ${row.decisionReason ? `<h3>${say('safety.decision')}</h3>${quote(row.decisionReason)}<p class="field-hint">${staff(row.decidedBy)} &middot; ${time(row.decidedAtUnix)}</p>` : ''}
        ${decide ? (own ? `<p class="callout">${say('safety.appeal.own')}</p>` : `<div class="button-row">${button('accept', t('safety.appeal.accept'), { id: row.id, about: row.username, tone: '' })}${button('reject', t('safety.appeal.reject'), { id: row.id, about: row.username })}</div>`) : ''}</article>`;
    };
    const show = () => {
      const { status } = bar.read(form);
      return pagedList(list, {
        label: t('safety.appeals'),
        at: (row) => row.filedAtUnix,
        load: async ({ from, limit, headers }) => listed(await staffApi(`/api/admin/anticheat/appeals${search({ status: status === 'all' ? '' : status, beforeId: from, limit })}`, { headers }), 'appeals'),
        draw: (found) => { rows = found; return rows.length ? rows.map(card).join('') : `<section class="panel">${emptyState(t('safety.appeals.none'))}</section>`; }
      });
    };
    const decide = (accept) => async (pressed) => {
      const row = rows.find((item) => String(item.id) === pressed.dataset.id);
      const answer = await change(`/api/admin/anticheat/appeals/${Number(row.id)}/decision`, {
        shardId: row.shardId, title: t(accept ? 'safety.appeal.accept_title' : 'safety.appeal.reject_title'), target: player(row.userId, row.username, row.shardId),
        effect: t(accept ? 'safety.appeal.accept_effect' : 'safety.appeal.reject_effect'), reasonHint: t('people.reason.player_reads'),
        confirm: t(accept ? 'safety.appeal.accept' : 'safety.appeal.reject'), tone: accept ? '' : 'danger', body: () => ({ accept })
      });
      if (!answer) return;
      done(t(accept ? 'safety.appeal.accept_done' : 'safety.appeal.reject_done'));
      await show();
    };
    wireActions(list, { accept: decide(true), reject: decide(false) });
    bar.wire(form, show);
    root.setAttribute('aria-busy', 'false');
    await show();
  });

