  // --- Notifications ----------------------------------------------------------------

  const NOTICE_PAGE = 100;
  /** NOT-007: this many of one type within this many seconds are shown as one. */
  const GROUP_FROM = 10;
  const GROUP_SECONDS = 60;

  /**
   * Notices, newest first, with those that came in a crowd as one group:
   * `{ items }`. A group stands where its newest notice stood.
   */
  function groupNotices(notices) {
    const byType = new Map();
    notices.forEach((notice) => byType.set(notice.type, [...(byType.get(notice.type) || []), notice]));
    const groupOf = new Map();
    byType.forEach((all) => {
      const list = [...all].sort((a, b) => unixOf(b.createdAt) - unixOf(a.createdAt));
      for (let first = 0; first < list.length;) {
        const start = unixOf(list[first].createdAt);
        let end = first;
        while (end < list.length && start - unixOf(list[end].createdAt) < GROUP_SECONDS) end += 1;
        if (end - first < GROUP_FROM) { first += 1; continue; }
        const group = { items: list.slice(first, end) };
        group.items.forEach((notice) => groupOf.set(notice, group));
        first = end;
      }
    });
    const shown = new Set();
    return notices.flatMap((notice) => {
      const entry = groupOf.get(notice) || { items: [notice] };
      if (shown.has(entry)) return [];
      shown.add(entry);
      return [entry];
    });
  }

  const ORDER_EVENTS = ['building_complete', 'research_complete', 'shipyard_complete', 'order_failed', 'order_not_started'];

  /** The page where the subject of a notice is. */
  function noticeAddress({ type, referenceType, referenceId, metadata }) {
    const facts = metadata || {};
    const event = facts.event || '';
    if (facts.combatReportId) return `/reports?battle=${id(facts.combatReportId)}`;
    if (facts.espionageReportId) return `/reports?spy=${id(facts.espionageReportId)}`;
    if (facts.missileReportId) return `/reports?missile=${id(facts.missileReportId)}`;
    if (event === 'joint_attack_invitation') return `/fleet?join=${id(facts.groupId)}`;
    if (event === 'application_received') return '/alliance/manage?tab=applications';
    if (event === 'invited') return '/alliance';
    if (event === 'circular') return '/messages?kind=alliance';
    if (event === 'season_reward') return '/achievements?tab=seasons';
    if (event.startsWith('gift_')) return '/shop?tab=gifts';
    if (event === 'ally_holding') return '/alliance/depot';
    if (facts.moonId && ORDER_EVENTS.includes(event)) return '/moons';
    if (facts.orderId) return `/shop?order=${id(facts.orderId)}`;
    if (facts.listingId) return '/marketplace?tab=mine';
    if (type === 'private_message' && referenceType === 'message' && referenceId) return `/messages?message=${id(referenceId)}`;
    return {
      fleet_arrived: '/fleet', fleet_returned: '/fleet', under_attack: '/overview', combat_report: '/reports', espionage_report: '/reports?tab=spy', espionage_detected: '/galaxy',
      building_complete: '/buildings', research_complete: '/research', shipyard_complete: '/shipyard', order_failed: '/overview',
      alliance_invite: '/alliance', alliance_message: '/messages?kind=alliance', alliance_application: '/alliance', alliance_membership: '/alliance', alliance_diplomacy: '/alliance/diplomacy',
      trade_offer: '/marketplace?tab=mine', trade_complete: '/marketplace?tab=mine', achievement_unlocked: '/achievements', private_message: '/messages',
      purchase_receipt: '/shop?tab=history', purchase_notice: '/shop?tab=history', security_notice: '/account/security', privacy_notice: '/account/privacy', joint_attack_invitation: '/fleet'
    }[type] || '';
  }

  /** The title in the language of the player. Only words of a person, such as an announcement, come from the server. */
  function noticeTitle(notice) {
    const { event = notice.type, code, name } = notice.metadata || {};
    if (notice.metadata?.isDemolition && event === 'building_complete') return t('social.notice.building_demolished');
    if (notice.metadata?.isDemolition && event === 'order_failed') return t('social.notice.demolition_failed');
    if (event === 'achievement_unlocked') return code ? t('social.notice.achievement_unlocked', { name: achievementName({ code, name: name || notice.title || '' }) }) : notice.title || noticeType(event);
    return texts[`social.notice.${event}`] ? t(`social.notice.${event}`) : notice.title || noticeType(notice.type);
  }
  /** The variant of the text: a notice may tell of a success or a failure. */
  const NOTICE_VARIANTS = {
    war_ended: ({ result }) => result,
    order_changed: ({ status }) => status,
    order_reviewed: ({ decision }) => decision,
    report_decided: ({ actionTaken }) => actionTaken,
    mission_turned_back: ({ reason }) => reason,
    colony_refused: ({ reason }) => reason,
    missiles_lost: ({ outcome }) => outcome
  };
  /** What happened, in the language of the player, or null if the notice says too little for it. */
  function noticeAbout(event, metadata) {
    const facts = { ...metadata, ...metadata.facts };
    if (event === 'order_changed' && facts.status !== 'paid') return texts[`commerce.order_about.${facts.status}`] ? t(`commerce.order_about.${facts.status}`) : null;
    if (event === 'expedition_result') return { empty: () => t('gameplay.result.empty'), resources: () => t('gameplay.result.resources', { amount: numeric(facts.metal) }), dark_matter: () => t('gameplay.result.dark_matter', { amount: numeric(facts.amount) }), damage: () => t('gameplay.result.damage', { amount: numeric(facts.lost), name: unitName(facts.shipType) }) }[facts.outcome]?.() ?? null;
    const variant = NOTICE_VARIANTS[event];
    const text = texts[`social.notice_about.${event}${variant ? `_${variant(facts)}` : ''}`];
    if (!text) return null;
    const where = (at) => typeof at === 'object' && at ? place(at) : at;
    const goods = TRADE_GOODS.filter((name) => numeric(facts[name])).map((name) => [name, facts[name]]);
    const values = {
      ...facts, from: where(facts.from), to: where(facts.to), target: where(facts.target), place: facts.rank, universe: facts.universe?.name,
      rank: event === 'rank_changed' && facts.rank ? rankName(facts.rank) : facts.rank,
      building: facts.building && buildingName(facts.building),
      amounts: goods.length ? amountsText(Object.fromEntries(goods)) : '',
      changes: listFormat.format(goods.map(([name, amount]) => `${signed(amount)} ${resourceName(name)}`)),
      until: facts.dueAt && formatDateTime(facts.dueAt * 1000),
      moves: facts.planets && listFormat.format(facts.planets.map(({ name, from, to }) => t('social.notice_move', { name, from: where(from), to: where(to) })))
    };
    if (event === 'account_banned' && facts.reason) values.reason = banReason(facts.reason);
    if (event === 'dark_matter_adjusted') values.amount = signed(facts.amount);
    if (event === 'purchase_receipt' && facts.darkMatter && facts.currency) Object.assign(values, { item: darkMatterText(facts.darkMatter), price: money(facts) });
    // Notices from before a fact was recorded keep the text of the server.
    return [...text.matchAll(/\{(\w+)\}/g)].every(([, name]) => values[name] || values[name] === 0) ? t(`social.notice_about.${event}${variant ? `_${variant(facts)}` : ''}`, values) : null;
  }

  /** What or where it happened, if the notice says so; otherwise the text of the server. */
  function noticeText(notice) {
    const { target, origin, event = notice.type, item, level, quantity, missing } = notice.metadata || {};
    if (ORDER_EVENTS.includes(event) && item) {
      const name = quantity ? unitName(item) : event === 'research_complete' || texts[`gameplay.tech.${ruleKey(item)}`] ? techName(item) : buildingName(item);
      if (event === 'order_failed' && notice.metadata?.isDemolition) {
        return target?.galaxy ? t('social.notice_at', { what: name, place: place(target) }) : name;
      }
      const what = quantity ? t('social.notice_units', { name, count: numeric(quantity) }) : t('social.notice_level', { name, level: numeric(level) });
      const where = target?.galaxy ? t('social.notice_at', { what, place: place(target) }) : what;
      if (event === 'order_failed') return `${where}. ${t('social.notice_refunded')}`;
      if (event === 'order_not_started') return `${where}. ${t('social.notice_unpaid', { missing: amountsText(missing) })}`;
      return where;
    }
    if (['gift_received', 'gift_accepted', 'gift_declined', 'gift_expired', 'shop_refund'].includes(event) && item) return premiumName({ code: item });
    if (event === 'circular') return notice.metadata?.facts?.subject || notice.message || '';
    const about = noticeAbout(event, notice.metadata || {});
    if (about) return about;
    if (texts[`social.notice.${event}`] && target?.galaxy) return origin?.galaxy ? t('social.notice_way', { from: place(origin), to: place(target) }) : place(target);
    if (event === 'fleet_returned' && origin?.galaxy) return place(origin);
    // Words of a person, and a notice from before its facts were recorded.
    return notice.message === notice.title ? '' : notice.message || '';
  }

  const NOTICE_SYMBOLS = {
    fleet_arrived: 'fleet', fleet_returned: 'm-return', under_attack: 'warning', combat_report: 'm-attack', espionage_report: 'm-espionage', espionage_detected: 'm-espionage',
    building_complete: 'buildings', research_complete: 'research', shipyard_complete: 'shipyard', order_failed: 'error', achievement_unlocked: 'trophy', private_message: 'messages',
    trade_offer: 'market', trade_complete: 'market', purchase_receipt: 'shop', purchase_notice: 'shop', security_notice: 'lock', privacy_notice: 'privacy', joint_attack_invitation: 'm-attack'
  };
  const noticeSymbol = (type) => NOTICE_SYMBOLS[type] || (type.startsWith('alliance') ? 'alliance' : 'info');
  const noticeType = (type) => named(`social.notice_type.${type}`, type);

  function noticeRow(notice) {
    const address = noticeAddress(notice);
    const text = noticeText(notice);
    const title = `<strong dir="auto">${escapeHtml(noticeTitle(notice))}</strong>`;
    const join = notice.metadata?.event === 'joint_attack_invitation';
    return `<li class="notice-row${notice.isRead ? '' : ' is-unread'}"><span class="order-icon${notice.type === 'under_attack' ? ' is-bad' : ''}">${icon(noticeSymbol(notice.type))}</span><div class="report-text">${address ? `<a href="${escapeHtml(address)}" data-visit="${escapeHtml(notice.id)}">${title}</a>` : title}${text ? `<span dir="auto">${escapeHtml(text)}</span>` : ''}<small>${escapeHtml(shortOf(notice.createdAt))}${notice.isRead ? '' : ` · ${escapeHtml(t('social.messages.unread'))}`}</small>${join ? `<a class="button compact" href="${escapeHtml(address)}" data-visit="${escapeHtml(notice.id)}">${escapeHtml(t('gameplay.joint.join'))}</a>` : ''}</div>${notice.isRead ? '' : `<button type="button" class="secondary compact-button" data-read="${escapeHtml(notice.id)}" aria-label="${escapeHtml(t('social.notices.read_named', { title: noticeTitle(notice) }))}">${escapeHtml(t('social.notices.read'))}</button>`}</li>`;
  }

  function noticeEntry({ items }) {
    if (items.length === 1) return noticeRow(items[0]);
    const unread = items.filter((notice) => !notice.isRead);
    const { type } = items[0];
    return `<li class="notice-row notice-group${unread.length ? ' is-unread' : ''}"><span class="order-icon">${icon(noticeSymbol(type))}</span><details><summary><strong>${escapeHtml(t('social.notices.group', { count: items.length, type: noticeType(type) }))}</strong><small>${escapeHtml(shortOf(items[0].createdAt))}${unread.length ? ` · ${escapeHtml(t('social.notices.group_unread', { count: unread.length }))}` : ''}</small></summary><ul>${items.map(noticeRow).join('')}</ul></details>${unread.length ? `<button type="button" class="secondary compact-button" data-read="${escapeHtml(unread.map((notice) => notice.id).join())}">${escapeHtml(t('social.notices.read'))}</button>` : ''}</li>`;
  }

  async function loadNotifications(root) {
    const tabs = [['list', t('page.notifications')], ['choices', t('social.notices.choices')]];
    const chosen = wantedTab(root, tabs);
    root.innerHTML = `${tabStrip(t('page.notifications'), tabs, chosen)}${tabPanel('list', chosen, `<section class="panel"><div class="mail-tools"><label class="check-line"><input type="checkbox" id="only-unread"><span>${escapeHtml(t('social.notices.only_unread'))}</span></label><button type="button" class="secondary compact-button" data-read-all>${escapeHtml(t('social.notices.read_all'))}</button></div><div id="notification-list"></div></section>`)}${tabPanel('choices', chosen, '<section class="panel" id="notice-choices"></section>')}`;
    const list = $('#notification-list', root);
    const onlyUnread = $('#only-unread', root);

    async function draw() {
      loading(list, t('gameplay.loading'));
      const wanted = onlyUnread.checked;
      try {
        const notices = await api(`/api/notifications?limit=${NOTICE_PAGE}${wanted ? '&unreadOnly=true' : ''}`);
        if (wanted !== onlyUnread.checked || !list.isConnected) return;
        pageHead.fill({ facts: [
          ['alerts', t('page.notifications'), formatNumber(notices.length)],
          ['messages', t('social.messages.unread'), formatNumber(notices.filter((notice) => !notice.isRead).length)]
        ] });
        const open = $$('details', list).map((node) => node.open);
        list.innerHTML = notices.length ? `<ul class="notice-list">${groupNotices(notices).map(noticeEntry).join('')}</ul>` : emptyState(t(wanted ? 'social.notices.none_unread' : 'social.notices.none'));
        $$('details', list).forEach((node, index) => { node.open = Boolean(open[index]); });
        $$('[data-read]', list).forEach((button) => button.addEventListener('click', () => withButtonLock(button, async () => {
          try { await Promise.all(button.dataset.read.split(',').map((notice) => send(`/api/notifications/${id(notice)}/read`))); }
          catch (error) { return tellRefusal(error, 'notices'); }
          shell.refresh();
          draw();
        })));
        // Opening what a notice is about is reading it. The request outlives the page.
        $$('[data-visit]', list).forEach((link) => link.addEventListener('click', () => {
          fetch(`${apiPrefix}/api/notifications/${id(link.dataset.visit)}/read`, { method: 'POST', credentials: 'same-origin', keepalive: true, headers: { 'Content-Type': 'application/json' }, body: '{}' }).catch(() => {});
        }));
        finish(list);
      } catch (error) { failure(list, error, draw); }
    }

    keepTab(root);
    onlyUnread.addEventListener('change', draw);
    wireDeeds(root, '[data-read-all]', async () => { await send('/api/notifications/read-all'); shell.refresh(); return t('social.notices.all_read'); }, draw);
    follow(root, ['notification'], draw);
    showNoticeChoices($('#notice-choices', root));
    await draw();
    root.setAttribute('aria-busy', 'false');
  }

  // --- How a player is told -----------------------------------------------------------

  const NOTICE_WAYS = ['inApp', 'sound', 'browser', 'email', 'sms'];

  async function showNoticeChoices(target) {
    const reload = () => showNoticeChoices(target);
    loading(target, t('gameplay.loading'));
    try {
      const choices = await api('/api/notifications/preferences');
      const groups = [...new Set(choices.map((choice) => choice.group))];
      const box = (choice, way) => `<input type="checkbox" data-type="${escapeHtml(choice.type)}" data-way="${way}" aria-label="${escapeHtml(t('social.notices.way_of', { way: t(`social.notices.way_${way}`), type: noticeType(choice.type) }))}"${choice[way] ? ' checked' : ''}${way === 'inApp' && choice.mandatory ? refusal(t('tooltips.notice_fixed')) : ''}>`;
      target.innerHTML = `${panelHead(t('social.notices.choices'))}<p>${escapeHtml(t('social.notices.choices_text'))}</p>${groups.map((group) => dataTable({
        caption: named(`social.notice_group.${group}`, group), rows: choices.filter((choice) => choice.group === group), empty: '', columns: [
          { label: t('social.notices.kind'), html: (choice) => `${escapeHtml(noticeType(choice.type))}${choice.mandatory ? ` <small>${escapeHtml(t('social.notices.always'))}</small>` : ''}` },
          ...NOTICE_WAYS.map((way) => ({ label: t(`social.notices.way_${way}`), html: (choice) => box(choice, way) })),
          { label: t('social.notices.from_priority'), html: (choice) => `<select data-type="${escapeHtml(choice.type)}" data-way="minPriority" aria-label="${escapeHtml(t('social.notices.way_of', { way: t('social.notices.from_priority'), type: noticeType(choice.type) }))}">${[1, 2, 3, 4, 5].map((level) => `<option value="${level}"${level === choice.minPriority ? ' selected' : ''}>${escapeHtml(t(`social.priority.${level}`))}</option>`).join('')}</select>` }
        ]
      })).join('')}<p class="form-feedback" role="status"></p>`;
      $$('[data-way]', target).forEach((input) => input.addEventListener('change', async () => {
        const { type, way } = input.dataset;
        const isBox = input.type === 'checkbox';
        const before = choices.find((choice) => choice.type === type);
        const undo = () => { if (isBox) input.checked = Boolean(before[way]); else input.value = before[way]; };
        // Browsers ask only now, when the player wants it.
        if (way === 'browser' && input.checked) {
          const allowed = globalThis.Notification && (Notification.permission === 'granted' || await Notification.requestPermission() === 'granted');
          if (!allowed) { undo(); return feedback(target, t('social.notices.browser_refused'), true); }
        }
        const value = isBox ? input.checked : numeric(input.value);
        input.disabled = true;
        try {
          await api(`/api/notifications/preferences/${id(type)}`, { method: 'PUT', body: jsonBody({ [way]: value }) });
          before[way] = value;
          feedback(target, t('social.notices.saved'));
        } catch (error) { undo(); feedback(target, reasonOf(error), true); }
        input.disabled = false;
      }));
      finish(target);
    } catch (error) { failure(target, error, reload); }
  }

  // --- Sound and browser alerts, on every page ------------------------------------------

  /** A short tone; made here, so there is no file to load. */
  function playTone() {
    const audio = new AudioContext();
    const tone = audio.createOscillator();
    const volume = audio.createGain();
    tone.frequency.value = 660;
    volume.gain.setValueAtTime(.12, audio.currentTime);
    volume.gain.exponentialRampToValueAtTime(.001, audio.currentTime + .5);
    tone.connect(volume).connect(audio.destination);
    tone.start();
    tone.stop(audio.currentTime + .5);
    tone.onended = () => audio.close();
  }

  const noticeAlerts = (() => {
    let choices = null;
    let last = null;
    let timer = 0;
    const newest = async () => { const answer = await captureApi('/api/notifications?limit=20&unreadOnly=true'); return answer.ok ? answer.value : null; };
    /** Asked once a page, and only when the first notice comes. */
    const load = async () => {
      if (!choices) {
        const answer = await captureApi('/api/notifications/preferences');
        if (answer.ok) choices = new Map(answer.value.map((choice) => [choice.type, choice]));
      }
      return choices;
    };
    /**
     * A11-008: an attack is announced at once, on whatever page the player is.
     * It is shown as well, so nobody depends on a sound or a screen reader.
     */
    const announceAttack = (notice) => {
      const address = noticeAddress(notice);
      notify({
        tone: 'danger', id: `attack-${id(notice.id)}`, title: noticeTitle(notice), text: noticeText(notice),
        action: window.location.pathname === address ? null : { label: t('page.overview'), run: () => openPage(address) }
      });
    };
    async function tell() {
      const [list, wanted] = await Promise.all([newest(), load()]);
      if (!list) return;
      // By time: a universe that moves to another database gets numbers from another range there.
      const from = last;
      last = { at: Math.max(from?.at ?? 0, ...list.map((notice) => unixOf(notice.createdAt))), told: new Set([...from?.told ?? [], ...list.map((notice) => notice.id)]) };
      const recent = list.filter((notice) => (from ? unixOf(notice.createdAt) >= from.at && !from.told.has(notice.id) : serverNow() / 1000 - unixOf(notice.createdAt) < 30));
      recent.filter((notice) => ['incoming_attack', 'incoming_missiles'].includes(notice.metadata?.event)).forEach(announceAttack);
      if (!wanted) return;
      const fresh = recent.filter((notice) => notice.priority >= numeric(wanted.get(notice.type)?.minPriority));
      if (fresh.some((notice) => wanted.get(notice.type)?.sound)) { try { playTone(); } catch (_) { /* no audio device */ } }
      const alerts = fresh.filter((notice) => wanted.get(notice.type)?.browser);
      if (!alerts.length || document.visibilityState === 'visible' || globalThis.Notification?.permission !== 'granted') return;
      const [first] = alerts;
      const alert = new Notification(alerts.length === 1 ? noticeTitle(first) : t('social.notices.several', { count: alerts.length }), { body: alerts.length === 1 ? noticeText(first) : '', tag: `universus-${first.id}` });
      alert.onclick = () => { window.focus(); openPage(alerts.length === 1 ? noticeAddress(first) || '/notifications' : '/notifications'); };
    }
    return {
      start() {
        realtime.on((event) => {
          if (event.data?.eventType !== 'notification.created') return;
          window.clearTimeout(timer);
          timer = window.setTimeout(tell, 500);
        });
      }
    };
  })();

