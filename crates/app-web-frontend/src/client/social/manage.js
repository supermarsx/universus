  // --- Alliance: managing -----------------------------------------------------------------

  const loadManage = (root) => loadForMembers(root, async (_, alliance, reload) => {
    const isFounder = alliance.myRank === 'founder';
    const isLeader = isFounder || alliance.myRank === 'leader';
    const may = (right) => isLeader || mayDo(alliance, right);
    const [members, ranks, applications, invitations] = await Promise.all([
      api('/api/alliance/members'), api('/api/alliance/ranks'),
      may('manage_members') ? api('/api/alliance/applications') : [], may('manage_members') ? api('/api/alliance/invitations') : []
    ]);
    const tabs = [
      may('manage_members') && ['applications', t('social.manage.applications'), applications.length],
      (may('manage_members') || may('kick_members') || may('manage_ranks')) && ['members', t('social.members')],
      ['ranks', t('social.manage.ranks')],
      may('send_announcements') && ['circular', t('social.manage.circular')],
      isLeader && ['page', t('social.manage.page')],
      isFounder && ['end', t('social.manage.hand_over')]
    ].filter(Boolean);
    const chosen = wantedTab(root, tabs);
    const lower = members.filter((member) => RANKS.indexOf(member.role) > RANKS.indexOf(alliance.myRank));
    const below = RANKS.slice(RANKS.indexOf(alliance.myRank) + 1).filter((rank) => rank !== 'founder');
    const rights = [...new Set(ranks.flatMap((rank) => rank.rights))].filter((right) => !IDLE_RIGHTS.includes(right));
    const parts = {
      applications: () => `<div class="columns"><section class="panel">${panelHead(t('social.manage.applications'), applications.length)}${applications.length ? `<ul class="plain-list">${applications.map((item) => `<li><span>${playerLink(item.userId, item.username)}<small>${escapeHtml(t('social.alliance.score', { count: numeric(item.points) }))} · ${momentOf(item.createdAt)}</small>${item.message ? `<span class="quoted" dir="auto">${escapeHtml(item.message)}</span>` : ''}</span><span class="button-row"><button type="button" class="compact-button" data-application="accept" data-id="${escapeHtml(item.id)}" data-name="${escapeHtml(item.username)}">${escapeHtml(t('social.accept'))}</button><button type="button" class="secondary compact-button" data-application="refuse" data-id="${escapeHtml(item.id)}" data-name="${escapeHtml(item.username)}">${escapeHtml(t('social.decline'))}</button></span></li>`).join('')}</ul>` : emptyState(t('social.manage.no_applications'))}</section>
        <section class="panel">${panelHead(t('social.manage.invitations'), invitations.length)}<form method="post" id="invite-form" class="rename-form" novalidate>${fieldHtml({ fieldId: 'invite-player', name: 'username', label: t('social.manage.invite_name'), max: 50, more: 'autocomplete="off" autocapitalize="off" spellcheck="false"' })}<button type="submit" class="secondary">${escapeHtml(t('social.manage.invite'))}</button><p class="form-feedback" role="status"></p></form>${invitations.length ? `<ul class="plain-list">${invitations.map((item) => `<li><span>${playerLink(item.userId, item.username)}<small>${momentOf(item.createdAt)}</small></span><button type="button" class="secondary compact-button" data-uninvite="${escapeHtml(item.id)}">${escapeHtml(t('social.manage.uninvite'))}</button></li>`).join('')}</ul>` : emptyState(t('social.manage.no_invitations'))}</section></div>`,
      members: () => `<section class="panel">${panelHead(t('social.members'), members.length)}<p>${escapeHtml(t('social.manage.members_text'))}</p>${dataTable({
        caption: t('social.alliance.members_caption'), rows: lower, empty: t('social.manage.nobody_below'), columns: [
          { label: t('social.player'), html: (member) => playerLink(member.userId, member.username) },
          { label: t('social.points'), number: true, value: (member) => formatNumber(member.points) },
          { label: t('social.alliance.rank'), html: (member) => (may('manage_ranks') ? `<select data-rank-of="${escapeHtml(member.userId)}" data-name="${escapeHtml(member.username)}" aria-label="${escapeHtml(t('social.manage.rank_of', { name: member.username }))}">${below.map((rank) => `<option value="${rank}"${rank === member.role ? ' selected' : ''}>${escapeHtml(rankName(rank))}</option>`).join('')}</select>` : escapeHtml(rankName(member.role))) },
          { label: t('social.manage.actions'), html: (member) => (may('kick_members') ? `<button type="button" class="danger compact-button" data-kick="${escapeHtml(member.userId)}" data-name="${escapeHtml(member.username)}">${escapeHtml(t('social.manage.kick'))}</button>` : '–') }
        ]
      })}</section>`,
      ranks: () => `<section class="panel">${panelHead(t('social.manage.ranks'))}<p>${escapeHtml(t(isFounder ? 'social.manage.ranks_text' : 'social.manage.ranks_read'))}</p>${dataTable({
        caption: t('social.manage.ranks_caption'), rows: ranks, empty: '', columns: [
          { label: t('social.alliance.rank'), value: (rank) => rankName(rank.rank) },
          ...rights.map((right) => ({ label: rightName(right), about: described(`tooltips.right.${right}`), html: (rank) => {
            const held = rank.rights.includes(right);
            const label = `${rankName(rank.rank)}: ${rightName(right)}`;
            const free = isFounder && !rank.fixed;
            return free ? `<input type="checkbox" data-right="${escapeHtml(right)}" data-of="${escapeHtml(rank.rank)}" aria-label="${escapeHtml(label)}"${held ? ' checked' : ''}>` : `${held ? icon('check') : '<span class="idle">–</span>'}<span class="sr-only">${escapeHtml(t(held ? 'social.yes' : 'social.no'))}</span>`;
          } }))
        ]
      })}<p class="form-feedback" role="status"></p></section>`,
      circular: () => `<section class="panel narrow-panel"><h2>${escapeHtml(t('social.manage.circular'))}</h2><p>${escapeHtml(t('social.manage.circular_text'))}</p><form method="post" id="circular-form" class="roomy-form" novalidate>${fieldHtml({ fieldId: 'circular-subject', name: 'subject', label: t('social.messages.subject'), max: 100 })}${fieldHtml({ fieldId: 'circular-text', name: 'text', label: t('social.messages.text'), kind: 'textarea', rows: 8, max: 5000 })}<p class="form-feedback" role="status"></p><button type="submit">${escapeHtml(t('social.manage.circular_send'))}</button></form></section>`,
      page: () => `<div class="columns"><section class="panel"><h2>${escapeHtml(t('social.manage.page'))}</h2><form method="post" id="page-form" class="roomy-form" novalidate>${fieldHtml({ fieldId: 'page-text', name: 'description', label: t('social.alliance.description'), kind: 'textarea', rows: 10, value: alliance.description, max: 5000, required: false, hint: t('social.alliance.markup') })}<label class="check-line"><input type="checkbox" name="open"${alliance.applicationsOpen ? ' checked' : ''}><span>${escapeHtml(t('social.manage.applications_open'))}</span></label><p class="form-feedback" role="status"></p><button type="submit">${escapeHtml(t('social.save'))}</button></form></section>
        <section class="panel"><h2>${escapeHtml(t('social.manage.logo'))}</h2>${allianceLogo(alliance)}<fieldset class="logo-choice"><legend>${escapeHtml(t('social.manage.logo_preset'))}</legend>${alliance.logoPresets.map((preset) => `<label><input type="radio" name="logo" value="${escapeHtml(preset)}"${!alliance.logoUrl && preset === alliance.logoPreset ? ' checked' : ''}><span>${icon(`l-${preset}`)}<span class="sr-only">${escapeHtml(named(`social.logo.${preset}`, preset))}</span></span></label>`).join('')}</fieldset><form method="post" id="logo-form" class="roomy-form" novalidate>${fieldHtml({ fieldId: 'logo-file', name: 'file', label: t('social.manage.logo_own'), kind: 'file', hint: t('social.manage.logo_hint'), more: 'accept="image/png,image/webp"' })}<p class="form-feedback" role="status"></p><button type="submit" class="secondary">${escapeHtml(t('social.manage.logo_send'))}</button></form></section></div>`,
      end: () => `<div class="columns"><section class="panel"><h2>${escapeHtml(t('social.manage.transfer'))}</h2><p>${escapeHtml(t('social.manage.transfer_text'))}</p><form method="post" id="transfer-form" class="roomy-form" novalidate>${choiceHtml({ fieldId: 'transfer-to', name: 'userId', label: t('social.manage.transfer_to'), empty: t('social.choose'), options: lower.map((member) => [member.userId, member.username]) })}<p class="form-feedback" role="status"></p><button type="submit" class="danger">${escapeHtml(t('social.manage.transfer'))}</button></form></section><section class="panel danger-panel"><h2>${escapeHtml(t('social.manage.disband'))}</h2><p>${escapeHtml(t('social.manage.disband_text', { tag: alliance.tag }))}</p><form method="post" id="disband-form" class="roomy-form" novalidate>${fieldHtml({ fieldId: 'disband-tag', name: 'tag', label: t('social.alliance.tag'), max: 8, more: 'autocomplete="off"' })}<p class="form-feedback" role="status"></p><button type="submit" class="danger">${escapeHtml(t('social.manage.disband'))}</button></form></section></div>`
    };
    root.innerHTML = `${tabStrip(t('page.alliance.manage'), tabs, chosen)}${tabs.map(([name]) => tabPanel(name, chosen, parts[name]())).join('')}`;
    keepTab(root);
    const again = () => { page.edited = false; reload(); };

    wireDeeds(root, '[data-application]', async ({ dataset }) => {
      await send(`/api/alliance/applications/${id(dataset.id)}/${dataset.application}`);
      return t(dataset.application === 'accept' ? 'social.manage.accepted' : 'social.manage.refused', { name: dataset.name });
    }, again);
    wireDeeds(root, '[data-uninvite]', async ({ dataset }) => { await api(`/api/alliance/invitations/${id(dataset.uninvite)}`, { method: 'DELETE' }); return t('social.manage.uninvited'); }, again);
    wireDeeds(root, '[data-kick]', async ({ dataset }) => {
      const sure = await confirmAction({ title: t('social.manage.kick_title', { name: dataset.name }), text: t('social.manage.kick_text'), confirm: t('social.manage.kick'), danger: true });
      if (!sure) return '';
      await send(`/api/alliance/members/${id(dataset.kick)}/kick`);
      return t('social.manage.kicked', { name: dataset.name });
    }, again);
    $$('[data-rank-of]', root).forEach((select) => select.addEventListener('change', async () => {
      select.disabled = true;
      try {
        await api(`/api/alliance/members/${id(select.dataset.rankOf)}/rank`, { method: 'PUT', body: jsonBody({ rank: select.value }) });
        notify({ tone: 'good', id: 'order', text: t('social.manage.ranked', { name: select.dataset.name, rank: rankName(select.value) }) });
      } catch (error) { tellRefusal(error); }
      again();
    }));
    $$('[data-right]', root).forEach((box) => box.addEventListener('change', async () => {
      const rank = ranks.find((item) => item.rank === box.dataset.of);
      const wanted = box.checked ? [...rank.rights, box.dataset.right] : rank.rights.filter((right) => right !== box.dataset.right);
      const note = $('#panel-ranks', root);
      box.disabled = true;
      try {
        await api(`/api/alliance/ranks/${id(rank.rank)}`, { method: 'PUT', body: jsonBody({ rights: wanted }) });
        rank.rights = wanted;
        feedback(note, t('social.saved'));
      } catch (error) { box.checked = !box.checked; feedback(note, reasonOf(error), true); }
      box.disabled = false;
      page.edited = false;
    }));
    const on = (selector, task) => { const form = $(selector, root); if (form) whenSent(form, (fields) => task(fields, form)); };
    on('#invite-form', async (fields) => {
      const name = fields.username.value.trim();
      await send('/api/alliance/invitations', { username: name });
      notify({ tone: 'good', id: 'order', text: t('social.manage.invited', { name }) });
      again();
    });
    const circularKeys = root._circularKeys ||= orderKeys();
    on('#circular-form', async (fields, form) => {
      const answer = await send('/api/alliance/circulars', circularKeys.sign({ subject: fields.subject.value.trim(), text: fields.text.value.trim() }));
      circularKeys.done();
      form.reset();
      page.edited = false;
      feedback(form, t('social.manage.circular_sent', { count: numeric(answer.recipients) }));
    });
    on('#page-form', async (fields, form) => {
      await api('/api/alliance', { method: 'PUT', body: jsonBody({ description: fields.description.value.trim(), applicationsOpen: fields.open.checked }) });
      page.edited = false;
      feedback(form, t('social.saved'));
    });
    $$('[name="logo"]', root).forEach((input) => input.addEventListener('change', async () => {
      try { await api('/api/alliance', { method: 'PUT', body: jsonBody({ logoPreset: input.value }) }); notify({ tone: 'good', id: 'order', text: t('social.saved') }); }
      catch (error) { tellRefusal(error); }
      again();
    }));
    on('#logo-form', async (fields) => {
      const [file] = fields.file.files;
      if (file.size > 256 * 1024) throw new Error(t('social.manage.logo_too_large'));
      await api('/api/alliance/logo', { method: 'PUT', body: file, headers: { 'Content-Type': file.type } });
      notify({ tone: 'good', id: 'order', text: t('social.saved') });
      again();
    });
    on('#transfer-form', async (fields) => {
      const name = fields.userId.selectedOptions[0].textContent;
      if (!await confirmAction({ title: t('social.manage.transfer_title', { name }), text: t('social.manage.transfer_text'), confirm: t('social.manage.transfer'), danger: true })) return;
      await send('/api/alliance/transfer', { userId: numeric(fields.userId.value) });
      notify({ tone: 'good', id: 'order', text: t('social.manage.transferred', { name }) });
      again();
    });
    on('#disband-form', async (fields) => {
      if (!await confirmAction({ title: t('social.manage.disband_title', { name: alliance.name }), text: t('social.manage.disband_sure'), confirm: t('social.manage.disband'), danger: true })) return;
      await send('/api/alliance/disband', { tag: fields.tag.value.trim() });
      window.location.assign('/alliance');
    });
  });

