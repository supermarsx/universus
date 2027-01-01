  // --- Profile of a player ------------------------------------------------------

  const badgeName = (badge) => badge.code?.endsWith('-badge') ? cosmeticName(badge) : named(`social.badge.${badge.code}.name`, badge.name);
  const badgeAbout = (badge) => badge.code?.endsWith('-badge') ? cosmeticAbout(badge) : (texts[`social.badge.${badge.code}.description`] ? t(`social.badge.${badge.code}.description`) : badge.description);
  const badgeTiles = (badges) => `<ul class="badge-tiles">${badges.map((badge) => `<li>${badgePicture(badge)}<span><strong>${escapeHtml(badgeName(badge))}</strong><small>${escapeHtml(badgeAbout(badge))}</small></span></li>`).join('')}</ul>`;

  // ISO codes in the order of the locally bundled flag-icons atlas.
  const profileFlags = 'AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW'.split(' ');
  function flagName(code) {
    return new Intl.DisplayNames(language, { type: 'region' }).of(code);
  }

  function profileFlag(code) {
    // XP is private-use and never goes through the regional names or atlas.
    if (code === 'XP') {
      const pirate = escapeHtml(t('social.profile.pirate'));
      return `<span class="profile-flag pirate-flag" role="img" aria-label="${pirate}" title="${pirate}">
        <svg viewBox="0 0 64 48" aria-hidden="true" focusable="false" fill="#fff9e8">
          <path d="M25 29v-4C12 18 18 4 32 4s20 14 7 21v4h-3v-4h-2v4h-4v-4h-2v4z"/>
          <path fill="#101217" d="M22 14l8 3c0 7-10 5-8-3m20 0-8 3c0 7 10 5 8-3m-10 5-2 4h4z"/>
          <path stroke="#fff9e8" stroke-width="4" d="M14 28l36 14M50 28 14 42"/>
          <path d="M15 30a3 3 0 1 1-3-5 3 3 0 1 1 4 2zM49 30a3 3 0 1 0 3-5 3 3 0 1 0-4 2zM15 40a3 3 0 1 0-3 5 3 3 0 1 0 4-2zM49 40a3 3 0 1 1 3 5 3 3 0 1 1-4-2z"/>
        </svg></span>`;
    }
    const index = profileFlags.indexOf(code);
    if (index < 0) return '';
    const name = escapeHtml(flagName(code));
    return `<span class="profile-flag flag-col-${index % 16} flag-row-${Math.floor(index / 16)}" role="img" aria-label="${name}" title="${name}"></span>`;
  }

  function flagChooser(selected) {
    const names = new Intl.DisplayNames(language, { type: 'region' });
    const { compare } = new Intl.Collator(language);
    const flags = profileFlags.map(code => [code, names.of(code)]).sort((a, b) => compare(a[1], b[1]));
    return `<label>${escapeHtml(t('social.profile.flag'))}<select name="flag">
      <option value="">${escapeHtml(t('social.profile.no_flag'))}</option>
      <option value="XP"${selected === 'XP' ? ' selected' : ''}>${escapeHtml(t('social.profile.pirate'))}</option>
      ${flags.map(([code, name]) => `<option value="${code}"${code === selected ? ' selected' : ''}>${escapeHtml(name)} (${code})</option>`).join('')}
    </select></label>`;
  }

  function profilePicture(cosmetics) {
    const picture = cosmetics.find(item => item.kind === 'avatar');
    return picture ? `<span class="player-portrait">${shopArt(picture.code, 'cosmetic')}</span>`
      : `<span class="order-icon player-portrait">${icon('account')}</span>`;
  }

  function profileRank(player, category) {
    const rank = numeric(player.ranks?.[category]);
    if (!(rank > 0)) return escapeHtml(t('social.rank.none'));
    const page = Math.ceil(rank / 50);
    return `<a href="/leaderboard?category=${id(category)}&amp;page=${page}">#${formatNumber(rank)}</a>`;
  }

  function milestoneRows(entries) {
    return `<ul class="profile-milestones">${entries.map(item =>
      `<li>${goalPicture(item)}<div><strong>${escapeHtml(achievementName(item))}</strong></div>
        <span>${escapeHtml(t('social.achievements.points', { count: numeric(item.points) }))}</span></li>`).join('')}</ul>`;
  }

  function recentMilestones(items) {
    if (!items?.length) return '';
    return `<h3>${escapeHtml(t('social.profile.recent'))}</h3>${milestoneRows(items.slice(0, 5))}
      ${items.length > 5 ? `<details class="profile-history"><summary>${escapeHtml(t('social.profile.older'))} · ${formatNumber(items.length - 5)}</summary></details>` : ''}`;
  }

  function profileReports(reports) {
    if (!reports?.length) return '';
    return `<section class="panel profile-intel">${panelHead(t('social.profile.intel'), null,
      `<a href="/reports?tab=spy">${escapeHtml(t('page.reports'))}</a>`)}
      <p class="field-hint">${escapeHtml(t('social.profile.locations'))}</p>
      <ul>${reports.map(report => `<li>
        <div>${galaxyLink(report)} · ${escapeHtml(placeKind(report.targetKind))}<small>${momentOf(report.createdAt)}</small></div>
        <div class="button-row"><a class="button secondary compact-button" href="/reports?spy=${id(report.id)}">${icon('m-espionage')}${escapeHtml(t('gameplay.fleet.open_spy'))}</a>
        <a class="button secondary compact-button" href="/simulator?spy=${id(report.id)}">${escapeHtml(t('page.simulator'))}</a></div>
      </li>`).join('')}</ul></section>`;
  }

  function wireProfileEditor(root, player) {
    const open = $('[data-edit-bio]', root);
    const form = $('#profile-editor', root);
    const output = $('[data-bio]', root);
    const close = () => {
      form.hidden = true;
      form.replaceChildren();
      output.hidden = open.hidden = false;
      open.focus({ preventScroll: true });
    };
    open.addEventListener('click', () => {
      form.innerHTML = `<div class="profile-flag-field">${flagChooser(player.flag)}
          <span data-flag-preview>${profileFlag(player.flag)}</span></div>
        ${communityEditor('player-bio', 'bio', t('social.profile.bio'), player.bio)}
        <p class="form-feedback" role="status"></p><div class="button-row">
        <button type="button" class="secondary" data-cancel-bio>${escapeHtml(t('shell.cancel'))}</button>
        <button type="submit">${escapeHtml(t('social.save'))}</button></div>`;
      output.hidden = open.hidden = true;
      form.hidden = false;
      wireCommunityEditors(form);
      form.elements.flag.addEventListener('change', () => {
        $('[data-flag-preview]', form).innerHTML = profileFlag(form.elements.flag.value);
      });
      $('[data-cancel-bio]', form).addEventListener('click', close);
      form.elements.bio.focus({ preventScroll: true });
    });
    let busy = false;
    whenSent(form, async fields => {
      if (busy || form.hidden) return;
      const flag = fields.flag.value;
      const body = jsonBody({ bio: fields.bio.value, flag });
      busy = true;
      const controls = Array.from(fields).filter(field => !field.disabled);
      controls.forEach(field => { field.disabled = true; });
      try {
        const saved = await api('/api/users/me/bio', { method: 'PUT', body });
        player.flag = flag;
        player.bio = saved.bio;
        $('[data-profile-flag]', root).innerHTML = profileFlag(flag);
        output.innerHTML = player.bio ? communityText(player.bio, true) : emptyState(t('social.profile.empty_bio'));
        wireCommunityText(output);
        close();
        notify({ tone: 'good', id: 'order', text: t('social.saved') });
      } finally {
        controls.forEach(field => { field.disabled = false; });
        busy = false;
      }
    });
  }

  function profileViewCount(player) {
    if (player.profileViews == null) return '';
    return `<span class="profile-views">${escapeHtml(t('social.profile.views'))} <strong>${formatNumber(player.profileViews)}</strong></span>`;
  }

  function profileVisibility(player, reload) {
    const title = t('social.profile.visibility');
    const views = choiceHtml({ fieldId: 'profile-views', name: 'views', label: t('social.profile.views'),
      value: player.viewVisibility, options: [
        ['public', t('social.profile.everyone')], ['private', t('social.profile.only_me')], ['off', t('social.profile.pause')]
      ] });
    const relations = choiceHtml({ fieldId: 'profile-sharing', name: 'sharing', label: t('social.relations.title'),
      value: player.showRelationships ? 'shared' : 'private', options: [
        ['private', t('social.profile.participants')], ['shared', t('social.profile.agreed')]
      ] });
    formDialog({
      title, submit: t('social.save'),
      fields: `${views}<p class="field-hint">${escapeHtml(t('social.profile.views_hint'))}</p>
        ${relations}<p class="field-hint">${escapeHtml(t('social.profile.sharing_hint'))}</p>`,
      task: async fields => {
        await api('/api/users/me/profile-visibility', { method: 'PUT', body: jsonBody({
          viewVisibility: fields.views.value, showRelationships: fields.sharing.value === 'shared'
        }) });
        reload();
        return t('social.saved');
      }
    });
  }

  async function loadPlayer(root) {
    const reload = () => loadPlayer(root);
    loading(root, t('gameplay.loading'));
    try {
      const me = await api('/api/users/me');
      const wanted = query().get('id') || String(me.id);
      const isMe = wanted === String(me.id);
      const [player, worn, blocks] = await Promise.all([
        isMe ? api(`/api/users/${id(wanted)}/profile`, { fresh: true }) : api(`/api/users/${id(wanted)}/profile?intel=true`, { cache: 'no-store' }),
        captureApi(`/api/shop-enhanced/worn?players=${id(wanted)}`), isMe ? { ok: true, value: [] } : captureApi('/api/player-blocks')]);
      const block = blocks.ok && blocks.value.find((item) => String(item.blockedUserId) === wanted);
      const cosmetics = worn.ok ? worn.value.filter((item) => ['avatar', 'badge', 'theme'].includes(item.kind)) : [];
      const awards = [
        ...player.badges.map(badge => badgeToken(badgePicture(badge), badgeName(badge), badgeAbout(badge))),
        ...cosmetics.filter(item => item.kind === 'badge').map(item => badgeToken(shopArt(item.code, 'cosmetic'), cosmeticName(item), cosmeticAbout(item))),
        ...(player.onVacation ? [vacationChip(t('social.on_vacation'))] : [])
      ];
      const wornLabels = cosmetics.filter(item => item.kind !== 'badge');
      root.innerHTML = `
        <section class="panel player-head">${profilePicture(cosmetics)}<div><h2>${playerName(player.username)}${player.staffBadge ? ' ' + chatBadge(player.staffBadge) : ''}<span data-profile-flag>${profileFlag(player.flag)}</span></h2><p class="profile-rank">${escapeHtml(t('page.leaderboard'))} · ${profileRank(player, 'total')}${profileViewCount(player)}</p>${awards.length ? `<div class="profile-awards">${awards.join('')}</div>` : ''}<p>${player.alliance ? allianceLink(player.alliance.id, player.alliance.tag, player.alliance.name) : escapeHtml(t('social.no_alliance'))}</p>${wornLabels.length ? `<ul class="chip-row" aria-label="${escapeHtml(t('social.profile.wears'))}">${wornLabels.map((item) => `<li>${rarityChip(item.rarity)} ${escapeHtml(cosmeticName(item))}</li>`).join('')}</ul>` : ''}</div>
          <div class="button-row">${isMe && player.viewVisibility && !meta('staff-view') ? `<button type="button" class="secondary compact-button" data-visibility>${icon('privacy')}${escapeHtml(t('social.profile.visibility'))}</button>` : ''}${isMe ? `<a class="button secondary" href="/achievements?tab=badges">${escapeHtml(t('social.profile.choose_badges'))}</a>` : `<a class="button" href="/messages?to=${id(player.username)}">${escapeHtml(t('social.profile.write'))}</a><button type="button" class="secondary" data-block>${escapeHtml(block ? t('social.block.edit', { scope: Object.fromEntries(BLOCK_SCOPES())[block.scope] }) : t('social.block.open'))}</button>${reportFlag(t('social.report.name'))}`}${!isMe && me.reviewTools ? staffReview.control(me, Number(player.id)) : ''}</div></section>
        ${isMe || player.bio ? `<section class="panel community-panel">${panelHead(t('social.profile.bio'), null, isMe ? `<button type="button" class="secondary compact-button" data-edit-bio aria-controls="profile-editor">${escapeHtml(t('social.profile.edit_bio'))}</button>` : reportFlag(t('social.report.bio_action'), 'data-report-bio'))}
          <div class="community-output" data-bio>${player.bio ? communityText(player.bio, true) : emptyState(t('social.profile.empty_bio'))}</div>${isMe ? '<form id="profile-editor" method="post" hidden novalidate></form>' : ''}</section>` : ''}
        <div data-relationships></div>
        ${isMe ? '' : profileReports(player.spyReports)}
        <div class="columns"><section class="panel">${panelHead(t('social.profile.standing'))}${dataTable({
          caption: t('social.profile.standing_caption'), rows: SCORE_KINDS, empty: '', columns: [
            { label: t('social.rank.category'), value: scoreName },
            { label: t('social.points'), number: true, about: t('tooltips.points'), value: (kind) => formatNumber(player.scores?.[kind]) },
            { label: t('social.rank.rank'), number: true, html: kind => profileRank(player, kind) }
          ]
        })}</section>
        <section class="panel">${panelHead(t('page.achievements'))}<p class="big-number">${escapeHtml(t('social.achievements.points', { count: numeric(player.achievementPoints) }))}</p><p>${escapeHtml(t('social.profile.earned', { count: numeric(player.achievementsEarned) }))}</p>${recentMilestones(player.recentAchievements)}<h3>${escapeHtml(t('social.badges'))}</h3>${player.badges.length ? badgeTiles(player.badges) : emptyState(t('social.profile.no_badges'))}</section></div>`;
      // Keep older awards in this profile's response until the disclosure opens.
      const history = $('.profile-history', root);
      if (history) {
        const showOlder = () => {
          if (!history.open) return;
          history.removeEventListener('toggle', showOlder);
          history.insertAdjacentHTML('beforeend', milestoneRows(player.recentAchievements.slice(5)));
        };
        history.addEventListener('toggle', showOlder);
      }
      wireCommunityText(root);
      if (isMe) wireProfileEditor(root, player);
      $('[data-visibility]', root)?.addEventListener('click', () => profileVisibility(player, reload));
      loadRelationships($('[data-relationships]', root), player, isMe);
      $('[data-block]', root)?.addEventListener('click', () => openBlock(player.username, reload, block || player.id));
      const report = kind => openReport({
        title: t('social.report.name_title', { name: player.username }), address: '/api/player-reports',
        target: { kind, targetId: player.id },
        subjects: [['player_profile', t('social.report.profile')], ['player_name', t('social.report.username')],
          ...(player.bio ? [['player_bio', t('social.profile.bio')]] : [])]
      });
      $('[data-report]', root)?.addEventListener('click', () => report('player_profile'));
      $('[data-report-bio]', root)?.addEventListener('click', () => report('player_bio'));
      finish(root);
      if (!isMe && root.isConnected && !meta('staff-view')) {
        // Count only a displayed profile. Background previews and prefetches are reads.
        const count = () => {
          if (root.isConnected && query().get('id') === wanted) {
            ask(`/api/users/${id(wanted)}/profile-view`, { method: 'POST', body: '{}' }).catch(() => {});
          }
        };
        if (document.hidden) {
          document.addEventListener('visibilitychange', count, { once: true });
          whenLeft(root, () => document.removeEventListener('visibilitychange', count));
        } else count();
      }
    } catch (error) { failure(root, error, reload); }
  }

  // --- Achievements, badges, seasons and the hall of fame ---------------------

  const career = (item) => /^career_(.+)_([1-8])$/.exec(item.code);
  // Server overrides also apply to built-in series. Notices and profiles only need names.
  const goalText = (item, key) => {
    if (!item.code) return '';
    for (const locale of [language, 'en-US']) {
      const value = item.translations?.[locale]?.[key] || (key === 'name' && item.names?.[locale]);
      if (typeof value === 'string' && value.trim()) return value;
    }
    return '';
  };
  const achievementName = (item) => {
    const override = goalText(item, 'name');
    if (override) return override;
    const track = career(item);
    if (track) return named('social.achievement.' + track[1] + '.name', item.name) + ' · ' + ['I','II','III','IV','V','VI','VII','VIII'][Number(track[2]) - 1];
    if (item.code === 'architect') return t('social.achievement.master_builder');
    return (item.code ? named(`social.achievement.${item.code}.name`, item.name) : t('social.achievements.secret'));
  };
  const achievementAbout = (item) => {
    const override = goalText(item, 'description');
    if (override) return override;
    const track = career(item);
    if (track && texts[`social.career.${track[1]}`]) return t(`social.career.${track[1]}`, { target: formatNumber(numeric(item.threshold)) });
    if (!item.code) return t('social.achievements.secret_about');
    return texts[`social.achievement.${item.code}.description`] ? t(`social.achievement.${item.code}.description`) : item.description;
  };
  function rewardText(reward) {
    if (!reward) return '';
    return reward.type === 'dark_matter' ? t('social.reward.dark_matter', { amount: numeric(reward.amount) })
      : t('social.reward.booster', { effect: effectName(reward.effect), percent: numeric(reward.percent), hours: numeric(reward.hours) });
  }

  function completionRate(item) {
    if (!item.code || !item.eligiblePlayers || !item.rarity) return '';
    const rate = item.completedPlayers / item.eligiblePlayers;
    const percent = new Intl.NumberFormat(language, { style: 'percent', maximumFractionDigits: 2 });
    const value = rate > 0 && rate < 0.0001 ? '<' + percent.format(0.0001)
      : rate < 1 && rate > 0.9999 ? '>' + percent.format(0.9999) : percent.format(rate);
    const about = t('social.achievements.population', { earned: formatNumber(item.completedPlayers), total: formatNumber(item.eligiblePlayers) });
    return `<span class="achievement-rate" tabindex="0" data-tip="${escapeHtml(about)}">
      ${rarityChip(item.rarity)} ${escapeHtml(t('social.achievements.rate', { percent: value }))}</span>`;
  }

  function achievementItem(item) {
    const goal = numeric(item.threshold);
    const progress = Math.min(numeric(item.progress), goal);
    const reward = rewardText(item.reward) || (item.badge ? t('social.badges') + ' · ' + badgeName({ code: item.badge, name: item.name }) : '');
    return `<li class="achievement${item.unlocked ? ' is-earned' : ''}">${goalPicture(item)}<div><h3>${escapeHtml(achievementName(item))}</h3><p>${escapeHtml(achievementAbout(item))}</p>${item.unlocked ? `<small>${escapeHtml(t('social.achievements.earned_at'))} ${momentOf(item.unlockedAt)}</small>` : goal ? `<progress max="${goal}" value="${progress}" aria-label="${escapeHtml(t('social.achievements.progress_of', { name: achievementName(item) }))}"></progress><small>${escapeHtml(t('gameplay.of', { amount: progress, total: goal }))}</small>` : ''}${completionRate(item)}</div><div class="achievement-worth">${item.points != null ? `<strong>${escapeHtml(t('social.achievements.points', { count: numeric(item.points) }))}</strong>` : ''}${reward ? `<small>${escapeHtml(reward)}</small>` : ''}</div></li>`;
  }

  // Show the next reachable rank for each track. Build the other ranks
  // only when the player opens that track.
  function goalList(items, tracks) {
    const individual = [];
    const families = new Map();
    for (const item of items) {
      const key = career(item)?.[1];
      if (!key) individual.push(item);
      else {
        if (!families.has(key)) families.set(key, []);
        families.get(key).push(item);
      }
    }
    const cards = individual.sort((a, b) => Number(b.unlocked) - Number(a.unlocked)).map(achievementItem);
    for (const ranks of families.values()) {
      ranks.sort((a,b) => numeric(a.threshold) - numeric(b.threshold));
      const next = ranks.find(rank => !rank.unlocked) || ranks.at(-1);
      const index = tracks.push(ranks) - 1;
      const progress = t('gameplay.of', { amount: ranks.filter(rank => rank.unlocked).length, total: ranks.length });
      cards.push(`<li class="career"><ul>${achievementItem(next)}</ul><details data-career="${index}"><summary>${escapeHtml(t('page.achievements'))} · ${escapeHtml(progress)}</summary></details></li>`);
    }
    return cards.join('');
  }

  function toggleCareer(details, ranks) {
    // The preview shows the next goal. Expanded, show the complete sequence once.
    details.previousElementSibling.hidden = details.open;
    if (details.open && !$('ul', details)) {
      details.insertAdjacentHTML('beforeend', `<ul>${ranks.map(achievementItem).join('')}</ul>`);
    }
  }

  function checkInPanel(status, progress) {
    const visit = progress?.sources?.find(item => item.source === 'visit');
    const steps = [];
    if (status?.enabled) {
      const bonus = !status.claimed && status.bonus > 0
        ? ' · ' + escapeHtml(t('social.check_in.bonus', { amount: formatNumber(status.bonus) })) : '';
      steps.push({ name: t('commerce.ledger_kind.shop'), href: '/shop', reward: darkMatterNamed(status.amount) + bonus,
        done: status.claimed, action: 'data-claim-day' });
    }
    if (visit) steps.push({ name: t('commerce.matrix.visit'), href: '/matrix-shop?tab=matrix',
      reward: icon('matrix') + '+' + escapeHtml(t('commerce.matrix.points', { points: visit.points })),
      done: progress.visitedToday, action: 'data-claim-signal' });
    if (!steps.length) return '';
    const claimed = steps.filter(step => step.done).length;
    const claim = t('social.check_in.claim');
    return `<section class="panel daily-steps"><div class="panel-heading">
      <h2>${escapeHtml(t('commerce.ledger_kind.daily_check_in'))}</h2>
      <span class="daily-count" role="status">${claimed} / ${steps.length}</span>
      <small class="field-hint">${escapeHtml(t('social.check_in.reset'))}</small></div>
      <ol>${steps.map((step, index) => `<li${step.done ? ' class="is-claimed"' : ''}>
        <span class="daily-index" aria-hidden="true">${step.done ? icon('check') : index + 1}</span>
        <div><a href="${step.href}">${escapeHtml(step.name)}</a><div class="daily-reward">${step.reward}</div></div>
        ${step.done ? statusChip(t('social.check_in.done'), 'good')
          : `<button type="button" class="compact-button" ${step.action} aria-label="${escapeHtml(claim + ' · ' + step.name)}">${escapeHtml(claim)}</button>`}
      </li>`).join('')}</ol></section>`;
  }

  function showCheckIn(root) {
    root._stopDaily?.();
    const target = $('[data-check-in]', root);
    if (!target || meta('staff-view')) return;
    const compact = target.hasAttribute('data-daily-shortcut');
    const jump = !compact && query().get('check-in') === '1';
    const endpoint = '/api/achievements/check-in';
    const matrix = '/api/shop-enhanced/matrix/';
    let timer, stopped = false, busy = false, status, progress, retry = false;
    const live = () => !stopped && target.isConnected;
    const schedule = () => {
      clearTimeout(timer);
      if (live()) timer = setTimeout(load, Math.min(retry ? 60000 : Infinity, 86401000 - serverNow() % 86400000));
    };
    function render(focus) {
      target.innerHTML = checkInPanel(status, progress);
      target.hidden = !target.innerHTML;
      if (target.hidden) return;
      const day = $('[data-claim-day]', target);
      const signal = $('[data-claim-signal]', target);
      for (const button of [day, signal]) {
        if (button) button.addEventListener('click', () => withButtonLock(button, () => claim(button === day)));
      }
      if (jump && !root.dataset.dailyOpened) {
        root.dataset.dailyOpened = 'true';
        target.scrollIntoView({ block: 'nearest' });
        focus = true;
      }
      if (focus) (day || signal || target).focus({ preventScroll: true });
    }
    async function load() {
      if (!live() || busy) return;
      busy = true;
      const [shop, signal] = await Promise.allSettled([api(endpoint, { fresh: true }), api(matrix + 'progress', { fresh: true })]);
      busy = false;
      if (!live()) return;
      status = shop.value;
      progress = signal.value;
      retry = shop.status === 'rejected' || signal.status === 'rejected';
      render(false);
      if (target.hidden && retry && !compact) {
        target.hidden = false;
        failure(target, shop.reason || signal.reason, load);
      }
      schedule();
    }
    async function claim(day) {
      if (busy || !live()) return;
      busy = true;
      clearTimeout(timer);
      const today = Math.floor(serverNow() / 86400000);
      try {
        if (day) status = await send(endpoint, { day: status.day });
        else progress = await send(matrix + 'visit');
        if (!live()) return;
        render(true);
        if (day && status.claimed) shell.refresh();
        if (!day && progress.visitedToday) notify({ tone: 'good', id: 'order', text: t('commerce.matrix.visited') });
      } catch (error) {
        if (live()) tellRefusal(error);
        retry = true;
      } finally {
        busy = false;
        if (live() && today !== Math.floor(serverNow() / 86400000)) load();
        else schedule();
      }
    }
    const stop = root._stopDaily = () => { stopped = true; clearTimeout(timer); };
    whenLeft(root, stop);
    load();
  }

  function badgeSettings(visibility, badges) {
    const choices = badges.filter(badge => badge.public !== false);
    const modes = [['auto', t('social.badges_auto')], ['selected', t('social.badges_selected')], ['none', t('social.badges_hide')]];
    return `<form method="post" id="badge-form" class="badge-form" novalidate>
      <label>${escapeHtml(t('social.badges_visibility'))}
        <select name="visibility">${modes.map(([mode, label]) => `<option value="${mode}"${mode === visibility ? ' selected' : ''}>${escapeHtml(label)}</option>`).join('')}</select>
      </label>
      <div data-selection${visibility === 'selected' ? '' : ' hidden'}>
        ${choices.length ? `<p>${escapeHtml(t('social.badges_text'))}</p><ul class="badge-choice">${choices.map(badge =>
          `<li><label class="field-check"><input type="checkbox" name="badge" value="${escapeHtml(badge.id)}"${badge.displaySlot ? ' checked' : ''}>${badgePicture(badge)}<span><strong>${escapeHtml(badgeName(badge))}</strong><small>${escapeHtml(badgeAbout(badge))}</small></span></label></li>`).join('')}</ul>` : emptyState(t('social.badges_none'))}
      </div>
      <p class="form-feedback" role="status"></p><button type="submit">${escapeHtml(t('social.badges_save'))}</button>
    </form>`;
  }

  function wireBadgeSettings(form) {
    const mode = form.elements.visibility;
    const picked = () => $$('[name="badge"]:checked', form);
    const limit = () => {
      const manual = mode.value === 'selected';
      const count = picked().length;
      $('[data-selection]', form).hidden = !manual;
      $('[type="submit"]', form).disabled = manual && (count < 1 || count > 3);
      $$('[name="badge"]', form).forEach(box => refuse(box, count >= 3 && !box.checked ? t('tooltips.badge_limit') : ''));
    };
    form.addEventListener('change', () => { feedback(form, ''); limit(); });
    limit();
    whenSent(form, async () => {
      const visibility = mode.value;
      const badgeIds = visibility === 'selected' ? picked().map(box => numeric(box.value)) : [];
      if (visibility === 'selected' && (badgeIds.length < 1 || badgeIds.length > 3)) return;
      await api('/api/achievements/badges/shown', { method: 'PUT', body: jsonBody({ visibility, badgeIds }) });
      feedback(form, t('social.badges_saved'));
    });
  }

  async function loadAchievements(root) {
    const reload = () => loadAchievements(root);
    loading(root, t('gameplay.loading'));
    try {
      const me = await api('/api/users/me', { fresh: true });
      const [list, badges, ladders, fame] = await Promise.all([
        api(`/api/achievements/user/${id(me.id)}/achievements`), api(`/api/achievements/user/${id(me.id)}/badges`), api('/api/achievements/ladders'), api('/api/achievements/hall-of-fame')
      ]);
      const earned = list.filter((item) => item.unlocked);
      pageHead.fill({ facts: [['trophy', t('page.achievements'), t('gameplay.of', { amount: earned.length, total: list.length })], ['ranking', t('social.points'), formatNumber(earned.reduce((total, item) => total + numeric(item.points), 0))]] });
      const tabs = [['goals', t('page.achievements')], ['badges', t('social.badges'), badges.length], ['seasons', t('social.seasons')], ['fame', t('social.fame')]];
      const chosen = wantedTab(root, tabs);
      // A secret one does not tell its group; those come last.
      const tracks = [];
      const groups = [...new Set(list.map((item) => item.category))].sort((a, b) => Number(!a) - Number(!b));
      const running = ladders.find((season) => season.isRunning) || ladders[0];
      root.innerHTML = `<div data-check-in role="status" tabindex="-1"></div>${tabStrip(t('page.achievements'), tabs, chosen)}
        ${tabPanel('goals', chosen, `<section class="panel achievement-sum"><p class="big-number">${escapeHtml(t('social.achievements.points', { count: earned.reduce((total, item) => total + numeric(item.points), 0) }))}</p><p>${escapeHtml(t('social.achievements.sum', { earned: earned.length, total: list.length }))}</p><progress max="${list.length}" value="${earned.length}" aria-label="${escapeHtml(t('social.achievements.sum', { earned: earned.length, total: list.length }))}"></progress></section>${groups.map((group) => `<section class="panel"><h2>${escapeHtml(group ? named(`social.achievement_group.${group}`, group) : t('social.achievements.secret'))}</h2><ul class="achievement-list">${goalList(list.filter((item) => item.category === group), tracks)}</ul></section>`).join('')}`)}
        ${tabPanel('badges', chosen, `<section class="panel">${panelHead(t('social.badges'))}${badgeSettings(me.badgeVisibility || 'auto', badges)}</section>`)}
        ${tabPanel('seasons', chosen, `<div data-season-worlds></div><div data-season-transfer></div><section class="panel">${panelHead(t('social.seasons'))}${ladders.length ? `<div class="season-pick">${choiceHtml({ fieldId: 'season', name: 'season', label: t('social.season'), value: running.id, options: ladders.map((season) => [season.id, season.name]) })}</div><div id="season-table"></div>` : emptyState(t('social.seasons_none'))}</section>`)}
        ${tabPanel('fame', chosen, fame.length ? fame.map(({ season, winners }) => `<section class="panel"><h2>${escapeHtml(season.name)}</h2><p class="field-hint">${momentOf(season.startsAt)} – ${momentOf(season.endsAt)}</p><ol class="winner-list">${winners.map((winner) => `<li><span class="rank-badge">${formatNumber(winner.rank)}</span>${playerLink(winner.userId, winner.name)}<strong>${formatNumber(winner.score)}</strong></li>`).join('')}</ol></section>`).join('') : `<section class="panel">${emptyState(t('social.fame_none'))}</section>`)}`;
      $$('[data-career]', root).forEach(details => details.addEventListener('toggle', () => {
        toggleCareer(details, tracks[Number(details.dataset.career)]);
      }));
      keepTab(root);
      showCheckIn(root);
      const form = $('#badge-form', root);
      if (form) wireBadgeSettings(form);
      if (typeof showSeasonWorlds === 'function') showSeasonWorlds(root);
      const pick = $('#season', root);
      if (pick) {
        pick.addEventListener('change', () => showSeason($('#season-table', root), pick.value));
        showSeason($('#season-table', root), pick.value);
      }
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

  async function showSeason(target, season) {
    loading(target, t('gameplay.loading'));
    target.dataset.season = season;
    try {
      const { season: about, entries, own } = await api(`/api/achievements/ladders/${id(season)}`);
      if (target.dataset.season !== season) return;
      const rewards = [...(about.rewards || [])];
      target.innerHTML = `<p>${escapeHtml(about.description || '')}</p><p class="field-hint">${momentOf(about.startsAt)} – ${momentOf(about.endsAt)} · ${escapeHtml(about.isFinal ? t('social.season_final') : about.isRunning ? t('social.season_running') : t('social.season_waiting'))}</p>
        ${rewards.length ? `<ul class="chip-row" aria-label="${escapeHtml(t('social.season_rewards'))}">${rewards.map((reward, index) => {
          const first = index ? numeric(rewards[index - 1].toRank) + 1 : 1;
          const range = first === reward.toRank ? formatNumber(first) : formatNumber(first) + '–' + formatNumber(reward.toRank);
          const title = reward.darkMatter ? t('social.season_reward', { rank: numeric(reward.toRank), amount: numeric(reward.darkMatter) }) : t('social.rank.position') + ' ' + range;
          return `<li class="level-chip">${escapeHtml(title)}${reward.cosmetic ? (reward.darkMatter ? ' + ' : ' · ') + escapeHtml(cosmeticName({ code: reward.cosmetic })) : ''}</li>`;
        }).join('')}</ul>` : ''}
        ${own ? `<p><strong>${escapeHtml(t('social.season_own', { rank: numeric(own.rank), score: numeric(own.score) }))}</strong></p>` : ''}${dataTable({
          caption: about.name, rows: entries, empty: t('social.season_empty'), isOwn: (entry) => own && entry.rank === own.rank, columns: [
            { label: t('social.player'), html: (entry) => `<span class="ranked"><span class="rank-badge">${formatNumber(entry.rank)}</span>${playerLink(entry.userId, entry.name)}</span>` },
            { label: t('social.points'), number: true, value: (entry) => formatNumber(entry.score) },
            { label: t('social.season_rewards'), value: (entry) => [
              entry.darkMatter && darkMatterText(entry.darkMatter),
              entry.cosmetic && cosmeticName({ code: entry.cosmetic })
            ].filter(Boolean).join(' + ') || '–' }
          ]
        })}`;
      finish(target);
    } catch (error) { failure(target, error, () => showSeason(target, season)); }
  }

