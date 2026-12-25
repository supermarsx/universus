  // --- Alliance: page of one, finding, founding ---------------------------------------

  const RANKS = ['founder', 'leader', 'officer', 'member', 'recruit'];
  const rankName = (rank) => named(`social.rank_name.${rank}`, rank);
  const rightName = (right) => named(`social.right.${right}`, right);
  /** Rights the server knows but nothing uses yet: a switch for them would be a promise. */
  const IDLE_RIGHTS = ['manage_resources', 'manage_territory'];

  function allianceLogo(alliance) {
    const own = /^\/api\/alliances\/\d+\/logo$/.test(alliance.logoUrl || '');
    return `<span class="alliance-logo">${own ? `<img src="${escapeHtml(`${apiPrefix}${alliance.logoUrl}`)}?v=${Date.now()}" alt="" width="72" height="72">` : icon(`l-${alliance.logoPreset || 'star'}`)}</span>`;
  }

  const allianceHead = (alliance, actions = '') => `<section class="panel alliance-head">${allianceLogo(alliance)}<div><h2><bdi>[${escapeHtml(alliance.tag)}] ${escapeHtml(alliance.name)}</bdi></h2><p>${escapeHtml(t('social.alliance.members', { count: numeric(alliance.memberCount) }))} · ${escapeHtml(t('social.alliance.score', { count: numeric(alliance.score) }))}${alliance.rank ? ` · ${escapeHtml(t('social.alliance.place', { rank: numeric(alliance.rank) }))}` : ''}</p><p class="field-hint">${escapeHtml(t('social.alliance.founded_by'))} ${playerLink(alliance.founderId, alliance.founderName)} · ${momentOf(alliance.createdAt)}</p></div><div class="button-row">${actions}</div></section>`;

  /** Only addresses of the web, and none that pretends to be another one with a name before the "@". */
  function webAddress(value) {
    try {
      const url = new URL(value);
      return ['http:', 'https:'].includes(url.protocol) && !url.username && !url.password ? url : null;
    } catch { return null; }
  }

  /**
   * The markup of ALL-013: **bold**, *italic*, lines with "- " for a list and
   * [text](https://...) for a link. Every piece is escaped by itself, so HTML stays
   * text. A link says where it goes, because its words are the player's own.
   */
  function markupHtml(text) {
    const inline = (part) => {
      let html = '';
      let from = 0;
      for (const found of part.matchAll(/\[([^[\]]+)\]\(([^()\s]+)\)|\*\*([^*]+)\*\*|\*([^*\s](?:[^*]*[^*\s])?)\*/g)) {
        const [whole, words, address, strong, soft] = found;
        const url = address && webAddress(address);
        html += escapeHtml(part.slice(from, found.index));
        if (url) html += `<a href="${escapeHtml(url.href)}" rel="nofollow ugc noopener noreferrer">${escapeHtml(words)}</a> (${escapeHtml(url.host)})`;
        else if (strong) html += `<strong>${inline(strong)}</strong>`;
        else if (soft) html += `<em>${inline(soft)}</em>`;
        else html += escapeHtml(whole);
        from = found.index + whole.length;
      }
      return html + escapeHtml(part.slice(from));
    };
    return String(text).replaceAll('\r\n', '\n').split(/\n{2,}/).filter((block) => block.trim()).map((block) => {
      const groups = [];
      for (const line of block.split('\n').filter((one) => one.trim())) {
        const item = /^\s*[-*]\s+(.+)$/.exec(line);
        const last = groups.at(-1);
        if (last && last.list === Boolean(item)) last.lines.push(item ? item[1] : line);
        else groups.push({ list: Boolean(item), lines: [item ? item[1] : line] });
      }
      return groups.map(({ list, lines }) => (list ? `<ul>${lines.map((line) => `<li>${inline(line)}</li>`).join('')}</ul>` : `<p>${lines.map(inline).join('\n')}</p>`)).join('');
    }).join('');
  }

  const allianceWords = (alliance) => (alliance.description ? `<div class="mail-body" dir="auto">${markupHtml(alliance.description)}</div>` : emptyState(t('social.alliance.no_description')));

  /** The own alliance, or null. */
  async function ownAlliance() {
    try { return await api('/api/alliance'); }
    catch (error) { if (error.status === 404) return null; throw error; }
  }
  const mayDo = (alliance, right) => Boolean(alliance?.myRights?.includes(right));

  /** Pages for members only: calls `show` with the alliance, or says how to get one. */
  async function loadForMembers(root, show) {
    const reload = () => loadForMembers(root, show);
    loading(root, t('gameplay.loading'));
    try {
      const alliance = await ownAlliance();
      if (alliance) await show(root, alliance, reload);
      else root.innerHTML = `<section class="panel empty-page">${icon('alliance')}<h2>${escapeHtml(t('social.alliance.none'))}</h2><p>${escapeHtml(t('social.alliance.none_text'))}</p><a class="button" href="/alliance/find">${escapeHtml(t('social.alliance.find'))}</a></section>`;
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

  async function loadAlliance(root) {
    const reload = () => loadAlliance(root);
    loading(root, t('gameplay.loading'));
    try {
      const wanted = query().get('id');
      const own = await ownAlliance();
      if (wanted && String(own?.id) !== wanted) await showOtherAlliance(root, wanted, own, reload);
      else if (own) await showOwnAlliance(root, own, reload);
      else await showAllianceDashboard(root, reload);
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

  async function showOwnAlliance(root, alliance, reload) {
    const [members, me, rules] = await Promise.all([api('/api/alliance/members'), api('/api/users/me'), jointRules()]);
    const attack = rules.acsAttackEnabled ? `<a class="button secondary" href="/fleet?mission=attack">${icon('m-attack')}${escapeHtml(t('gameplay.mission.acs_attack'))}</a>` : '';
    const defend = rules.acsDefendEnabled ? `<a class="button secondary" href="/fleet?mission=acs_defend">${icon('defences')}${escapeHtml(t('gameplay.mission.acs_defend'))}</a>` : '';
    const isFounder = alliance.myRank === 'founder';
    pageHead.fill({ facts: [['alliance', t('social.members'), formatNumber(members.length)], ['ranking', t('social.points'), formatNumber(alliance.score)]] });
    root.innerHTML = `${allianceHead(alliance, `${attack}${defend}<a class="button secondary" href="/chat?channel=alliance">${escapeHtml(t('page.chat'))}</a>${isFounder ? '' : `<button type="button" class="danger" data-leave>${escapeHtml(t('social.alliance.leave'))}</button>`}`)}
      <div class="play-columns"><div class="play-main"><section class="panel">${panelHead(t('social.members'), members.length)}${dataTable({
        caption: t('social.alliance.members_caption'), rows: members, empty: t('social.alliance.no_members'), isOwn: (member) => String(member.userId) === String(me.id), columns: [
          { label: t('social.player'), html: (member) => `${playerLink(member.userId, member.username)}${member.online ? ` ${statusChip(t('social.online'), 'good')}` : ''}` },
          { label: t('social.alliance.rank'), value: (member) => rankName(member.role) },
          { label: t('social.points'), number: true, value: (member) => formatNumber(member.points) },
          { label: t('social.alliance.joined'), html: (member) => momentOf(member.joinedAt) }
        ]
      })}</section></div><div class="play-side"><section class="panel"><h2>${escapeHtml(t('social.alliance.about'))}</h2>${allianceWords(alliance)}</section><section class="panel"><h2>${escapeHtml(t('social.alliance.my_rank'))}</h2><p><strong>${escapeHtml(rankName(alliance.myRank))}</strong></p>${alliance.myRights.filter((right) => !IDLE_RIGHTS.includes(right)).length ? `<ul class="fact-list">${alliance.myRights.filter((right) => !IDLE_RIGHTS.includes(right)).map((right) => `<li>${icon('check')}<span>${escapeHtml(rightName(right))}</span></li>`).join('')}</ul>` : emptyState(t('social.alliance.no_rights'))}</section></div></div>`;
    wireDeeds(root, '[data-leave]', async () => {
      const sure = await confirmAction({ title: t('social.alliance.leave_title', { name: alliance.name }), text: t('social.alliance.leave_text'), confirm: t('social.alliance.leave'), danger: true });
      if (!sure) return '';
      await send('/api/alliance/leave');
      return t('social.alliance.left', { name: alliance.name });
    }, reload);
  }

  async function showOtherAlliance(root, wanted, own, reload) {
    const [alliance, members] = await Promise.all([api(`/api/alliances/${id(wanted)}`), api(`/api/alliances/${id(wanted)}/members`)]);
    const [applied, relations] = await Promise.all([own ? [] : api('/api/alliance/my-applications'), mayDo(own, 'manage_diplomacy') || mayDo(own, 'declare_war') ? api('/api/alliance/diplomacy') : null]);
    const waiting = applied.find((item) => String(item.allianceId) === String(alliance.id));
    const same = (item) => String(item.allianceId) === String(alliance.id);
    const atWar = relations?.wars.some((war) => same(war) && !war.endedAt);
    const hasPact = relations?.pacts.some(same);
    const actions = [
      !own && waiting ? `<span class="status-chip">${escapeHtml(t('social.alliance.applied'))}</span>` : '',
      !own && !waiting && alliance.applicationsOpen ? `<button type="button" data-apply>${escapeHtml(t('social.alliance.apply'))}</button>` : '',
      !own && !waiting && !alliance.applicationsOpen ? `<span class="status-chip locked">${escapeHtml(t('social.alliance.closed'))}</span>` : '',
      hasPact ? statusChip(t('social.pact.have'), 'good') : '', atWar ? statusChip(t('social.war.have'), 'danger') : '',
      mayDo(own, 'manage_diplomacy') && !hasPact && !atWar ? `<button type="button" class="secondary" data-pact>${escapeHtml(t('social.pact.offer'))}</button>` : '',
      mayDo(own, 'declare_war') && !hasPact && !atWar ? `<button type="button" class="danger" data-war>${escapeHtml(t('social.war.declare'))}</button>` : '',
      `<button type="button" class="secondary" data-report>${escapeHtml(t('social.report.open'))}</button>`
    ].join('');
    root.innerHTML = `<p class="back-link"><a href="/alliance/find">${escapeHtml(t('social.alliance.back'))}</a></p>${allianceHead(alliance, actions)}<div class="columns"><section class="panel"><h2>${escapeHtml(t('social.alliance.about'))}</h2>${allianceWords(alliance)}</section><section class="panel">${panelHead(t('social.members'), members.length)}${dataTable({
      caption: t('social.alliance.members_caption'), rows: members, empty: t('social.alliance.no_members'), columns: [
        { label: t('social.player'), html: (member) => playerLink(member.userId, member.username) },
        { label: t('social.alliance.rank'), value: (member) => rankName(member.role) },
        { label: t('social.points'), number: true, value: (member) => formatNumber(member.points) }
      ]
    })}</section></div>`;
    $('[data-apply]', root)?.addEventListener('click', () => openApplication(alliance, reload));
    $('[data-report]', root).addEventListener('click', () => openReport({ title: t('social.report.alliance_title', { name: alliance.name }), address: '/api/player-reports', target: { kind: 'alliance_text', targetId: alliance.id } }));
    wireDeeds(root, '[data-pact]', async () => {
      await send('/api/alliance/diplomacy/pacts', { allianceId: alliance.id });
      return t('social.pact.offered', { name: alliance.name });
    }, reload);
    $('[data-war]', root)?.addEventListener('click', () => openWar(alliance, reload));
  }

  function openApplication(alliance, done) {
    formDialog({
      title: t('social.alliance.apply_title', { name: alliance.name }), submit: t('social.alliance.apply'),
      fields: fieldHtml({ fieldId: 'apply-text', name: 'message', label: t('social.alliance.apply_text'), kind: 'textarea', max: 1000, required: false }),
      task: async (fields) => {
        await send(`/api/alliances/${id(alliance.id)}/applications`, { message: fields.message.value.trim() });
        done();
        return t('social.alliance.apply_done', { name: alliance.name });
      }
    });
  }

  function openWar(alliance, done) {
    formDialog({
      title: t('social.war.declare_title', { name: alliance.name }), text: t('social.war.declare_text'), submit: t('social.war.declare'), danger: true,
      fields: fieldHtml({ fieldId: 'war-text', name: 'message', label: t('social.war.message'), kind: 'textarea', max: 500, required: false }),
      task: async (fields) => {
        await send('/api/alliance/diplomacy/wars', { allianceId: alliance.id, message: fields.message.value.trim() });
        done();
        return t('social.war.declared', { name: alliance.name });
      }
    });
  }

  /** Personal actions for a player who has not joined an alliance. */
  async function showAllianceDashboard(root, reload) {
    const [invitations, applications, home] = await Promise.all([
      api('/api/alliance/my-invitations'), api('/api/alliance/my-applications'), chosenPlanet(root)
    ]);
    pageHead.fill({ facts: [
      ['messages', t('social.alliance.invitations'), formatNumber(invitations.length)],
      ['alliance', t('social.alliance.my_applications'), formatNumber(applications.length)]
    ] });
    root.innerHTML = `<section class="panel alliance-head"><span class="alliance-logo">${icon('alliance')}</span>
      <h2>${escapeHtml(t('social.alliance.none'))}</h2>
      <a class="button" href="/alliance/find">${escapeHtml(t('social.alliance.find'))}</a></section>
      ${invitations.length ? `<section class="panel">${panelHead(t('social.alliance.invitations'), invitations.length)}<ul class="plain-list">${invitations.map((item) => `<li><span>${allianceLink(item.allianceId, item.allianceTag, item.allianceName)}${item.message ? `<small dir="auto">${escapeHtml(item.message)}</small>` : ''}<small>${escapeHtml(t('social.alliance.until'))} ${momentOf(item.expiresAt)}</small></span><span class="button-row"><button type="button" class="compact-button" data-accept="${escapeHtml(item.id)}" data-name="${escapeHtml(item.allianceName)}">${escapeHtml(t('social.accept'))}</button><button type="button" class="secondary compact-button" data-decline="${escapeHtml(item.id)}">${escapeHtml(t('social.decline'))}</button></span></li>`).join('')}</ul></section>` : ''}
      ${applications.length ? `<section class="panel">${panelHead(t('social.alliance.my_applications'), applications.length)}<ul class="plain-list">${applications.map((item) => `<li><span>${allianceLink(item.allianceId, item.allianceTag, item.allianceName)}<small>${momentOf(item.createdAt)}</small></span><button type="button" class="secondary compact-button" data-retract="${escapeHtml(item.id)}">${escapeHtml(t('social.alliance.retract'))}</button></li>`).join('')}</ul></section>` : ''}
      <section class="panel"><h2>${escapeHtml(t('social.alliance.found_title'))}</h2><p>${escapeHtml(t('social.alliance.found_text'))}</p><form method="post" id="found-form" class="roomy-form" novalidate>${fieldHtml({ fieldId: 'found-name', name: 'name', label: t('social.alliance.name'), min: 3, max: 50 })}${fieldHtml({ fieldId: 'found-tag', name: 'tag', label: t('social.alliance.tag'), min: 2, max: 8, hint: t('social.alliance.tag_hint'), more: 'pattern="[A-Za-z0-9]+" autocapitalize="characters" spellcheck="false"' })}${fieldHtml({ fieldId: 'found-text', name: 'description', label: t('social.alliance.description'), kind: 'textarea', rows: 4, max: 5000, required: false, hint: t('social.alliance.markup') })}${choiceHtml({ fieldId: 'found-from', name: 'from', label: t('social.alliance.paid_from'), value: home.planet.id, options: home.planets.map((planet) => [planet.id, `${planet.name} ${place(planet)}`]) })}<p class="form-feedback" role="status"></p><button type="submit">${escapeHtml(t('social.alliance.found'))}</button></form></section>`;
    wireDeeds(root, '[data-accept]', async (button) => { await send(`/api/alliance/my-invitations/${id(button.dataset.accept)}/accept`); return t('social.alliance.welcome', { name: button.dataset.name }); }, reload);
    wireDeeds(root, '[data-decline]', async (button) => { await send(`/api/alliance/my-invitations/${id(button.dataset.decline)}/decline`); return t('social.alliance.declined'); }, reload);
    wireDeeds(root, '[data-retract]', async (button) => { await api(`/api/alliance/my-applications/${id(button.dataset.retract)}`, { method: 'DELETE' }); return t('social.alliance.retracted'); }, reload);
    const found = $('#found-form', root);
    whenSent(found, async (fields) => {
      await send('/api/alliances', { name: fields.name.value.trim(), tag: fields.tag.value.trim(), description: fields.description.value.trim(), planetId: numeric(fields.from.value) });
      notify({ tone: 'good', id: 'order', text: t('social.alliance.welcome', { name: fields.name.value.trim() }) });
      page.edited = false;
      shell.refresh();
      reload();
    });
  }

  /** The public directory has no dependency on membership or a selected planet. */
  async function showAllianceSearch(root) {
    root.innerHTML = `<p class="back-link"><a href="/alliance">${escapeHtml(t('page.alliance.dashboard'))}</a></p>
      <section class="panel">${panelHead(t('social.alliance.find'))}<form method="post" id="alliance-search" class="rename-form" role="search" novalidate>${fieldHtml({ fieldId: 'search-text', name: 'search', label: t('social.alliance.search'), required: false, max: 50 })}<button type="submit" class="secondary">${escapeHtml(t('social.alliance.search_go'))}</button></form><div id="alliance-results"></div></section>`;
    const results = $('#alliance-results', root);
    const search = $('#alliance-search', root);
    const state = { text: '', page: 1 };
    const draw = async () => {
      loading(results, t('gameplay.loading'));
      const { text, page: wantedPage } = state;
      try {
        const found = await api(`/api/alliances?search=${id(text)}&page=${wantedPage}`);
        if (text !== state.text || wantedPage !== state.page) return;
        const pages = Math.max(1, Math.ceil(numeric(found.total) / Math.max(1, numeric(found.pageSize))));
        results.innerHTML = `${found.alliances.length ? `<ul class="alliance-list">${found.alliances.map((item) => `<li>${allianceLogo(item)}<span>${allianceLink(item.id, item.tag, item.name)}<small>${escapeHtml(t('social.alliance.members', { count: numeric(item.memberCount) }))} · ${escapeHtml(t('social.alliance.score', { count: numeric(item.score) }))}</small></span>${item.applicationsOpen ? statusChip(t('social.alliance.open'), 'good') : `<span class="status-chip locked">${escapeHtml(t('social.alliance.closed'))}</span>`}</li>`).join('')}</ul>` : emptyState(t('social.alliance.nothing_found'))}${pages > 1 ? `${pager(wantedPage, pages)}` : ''}`;
        $$('[data-page]', results).forEach((button) => button.addEventListener('click', () => { state.page = numeric(button.dataset.page); draw(); }));
        finish(results);
      } catch (error) { failure(results, error, draw); }
    };
    whenSent(search, async (fields) => { state.text = fields.search.value.trim(); state.page = 1; await draw(); });
    await draw();
  }

  async function loadAllianceSearch(root) {
    const reload = () => loadAllianceSearch(root);
    loading(root, t('gameplay.loading'));
    try {
      await showAllianceSearch(root);
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

