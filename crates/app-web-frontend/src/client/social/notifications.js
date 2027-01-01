  // --- Notifications ----------------------------------------------------------------

  const NOTICE_PAGE = 30;
  /** NOT-007: this many of one type within this many seconds are shown as one. */
  const GROUP_FROM = 10;
  const GROUP_SECONDS = 60;

  /**
   * Notices, newest first, with those that came in a crowd as one group:
   * `{ items }`. A group stands where its newest notice stood.
   */
  function groupNotices(notices) {
    const byType = new Map();
    notices.forEach((notice) => {
      if (!byType.has(notice.type)) byType.set(notice.type, []);
      byType.get(notice.type).push(notice);
    });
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

  const STORAGE_EVENTS = ['storage_near_full', 'storage_full'];
  const storageResource = key => ['metal', 'crystal', 'deuterium'].includes(key) ? key : null;

  /** The page where the subject of a notice is. */
  function noticeAddress({ type, referenceType, referenceId, metadata }) {
    const facts = metadata || {};
    const event = facts.event || '';
    if (STORAGE_EVENTS.includes(event || type)) {
      const planet = facts.planetId ?? facts.facts?.planetId;
      return Number.isSafeInteger(planet) && planet > 0 ? `/buildings?planet=${planet}` : '/buildings';
    }
    if (facts.combatReportId) return `/reports?battle=${id(facts.combatReportId)}`;
    if (facts.espionageReportId) return `/reports?spy=${id(facts.espionageReportId)}`;
    if (facts.missileReportId) return `/reports?missile=${id(facts.missileReportId)}`;
    if (event === 'joint_attack_invitation') return `/fleet?join=${id(facts.groupId)}`;
    if (event === 'player_friend_request' || event === 'player_war') return '/players';
    if (event === 'application_received') return '/alliance/manage?tab=applications';
    if (event === 'invited') return '/alliance';
    if (event === 'circular') return '/messages?kind=alliance';
    if (event === 'building_queued' || event === 'building_cancelled') return facts.facts?.order?.moonId ? '/moons' : '/buildings';
    if (event === 'research_adjusted') return '/research';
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
      trade_offer: '/marketplace?tab=mine', trade_complete: '/marketplace?tab=mine', achievement_unlocked: '/achievements', private_message: '/messages', chat_mention: '/chat',
      purchase_receipt: '/shop?tab=history', purchase_notice: '/shop?tab=history', security_notice: '/account/security', privacy_notice: '/account/privacy', joint_attack_invitation: '/fleet'
    }[type] || '';
  }

  /** The title in the language of the player. Only words of a person, such as an announcement, come from the server. */
  function noticeTitle(notice) {
    const { event = notice.type, code, name } = notice.metadata || {};
    if (notice.metadata?.isDemolition && event === 'building_complete') return t('social.notice.building_demolished');
    if (notice.metadata?.isDemolition && event === 'order_failed') return t('social.notice.demolition_failed');
    if (event === 'achievement_unlocked') return code ? t('social.notice.achievement_unlocked', { name: achievementName({ code, names: notice.metadata?.names, name: name || notice.title || '' }) }) : notice.title || noticeType(event);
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
  function expeditionSummary(facts) {
    switch (facts.outcome) {
      case 'resources':
        if (facts.crystal != null) return t('gameplay.result.crystal', { amount: numeric(facts.crystal) });
        if (facts.deuterium != null) return t('gameplay.result.deuterium', { amount: numeric(facts.deuterium) });
        return t('gameplay.result.resources', { amount: numeric(facts.metal) });
      case 'ships': return t('gameplay.result.salvage', { amount: numeric(facts.amount), name: unitName(facts.shipType) });
      case 'black_hole': return t('gameplay.result.black_hole', { amount: formatNumber(facts.lost) });
      case 'empty': return t('gameplay.result.empty');
      case 'dark_matter': return t('gameplay.result.dark_matter', { amount: numeric(facts.amount) });
      case 'damage': return t('gameplay.result.damage', { amount: numeric(facts.lost), name: unitName(facts.shipType) });
      case 'pirates':
      case 'aliens':
        return t('gameplay.result.encounter', {
          enemy: t('gameplay.simulator.exp_' + facts.outcome), strength: numeric(facts.strengthPercent),
          rounds: numeric(facts.rounds), lost: formatNumber(facts.lost), enemyLost: formatNumber(facts.enemyLost)
        });
      default: return null;
    }
  }

  function noticeAbout(event, metadata) {
    const facts = { ...metadata, ...metadata.facts };
    if (event === 'order_changed' && facts.status !== 'paid') return texts[`commerce.order_about.${facts.status}`] ? t(`commerce.order_about.${facts.status}`) : null;
    if (event === 'expedition_result') return expeditionSummary(facts);
    if (event === 'season_reward' && facts.cosmetic) {
      const item = cosmeticName({ code: facts.cosmetic });
      const prize = [facts.darkMatter && darkMatterText(facts.darkMatter), facts.cosmeticGranted ? item : item + ' (' + t('commerce.owned') + ')'].filter(Boolean).join(' + ');
      return [facts.season, t('social.rank.position') + ' ' + formatNumber(facts.rank), prize].join(' · ');
    }
    const variant = NOTICE_VARIANTS[event];
    const text = texts[`social.notice_about.${event}${variant ? `_${variant(facts)}` : ''}`];
    if (!text) return null;
    const where = (at) => typeof at === 'object' && at ? place(at) : at;
    const goods = TRADE_GOODS.filter((name) => numeric(facts[name])).map((name) => [name, facts[name]]);
    const values = {
      ...facts, from: where(facts.from), to: where(facts.to), target: where(facts.target), place: facts.rank, universe: facts.universe?.name,
      rank: event === 'rank_changed' && facts.rank ? rankName(facts.rank) : facts.rank,
      building: facts.building ? buildingName(facts.building) : facts.order?.building && buildingName(facts.order.building),
      targetLevel: facts.order?.level,
      technology: facts.technology && techName(facts.technology),
      amounts: goods.length ? amountsText(Object.fromEntries(goods)) : '',
      changes: listFormat.format(goods.map(([name, amount]) => `${signed(amount)} ${resourceName(name)}`)),
      until: facts.dueAt && formatDateTime(facts.dueAt * 1000),
      moves: facts.planets && listFormat.format(facts.planets.map(({ name, from, to }) => t('social.notice_move', { name, from: where(from), to: where(to) })))
    };
    if (STORAGE_EVENTS.includes(event)) values.resource = storageResource(facts.resource) && resourceName(facts.resource);
    if (event === 'account_banned' && facts.reason) values.reason = banReason(facts.reason);
    if (event === 'shop_granted') values.item = facts.cosmetic ? cosmeticName(facts) : premiumName(facts);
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
    building_complete: 'buildings', research_complete: 'research', shipyard_complete: 'shipyard', order_failed: 'error', achievement_unlocked: 'trophy', private_message: 'messages', chat_mention: 'chat',
    trade_offer: 'market', trade_complete: 'market', purchase_receipt: 'shop', purchase_notice: 'shop', security_notice: 'lock', privacy_notice: 'privacy', joint_attack_invitation: 'm-attack'
  };
  function noticeSymbol(type, metadata) {
    if (STORAGE_EVENTS.includes(type)) return storageResource(metadata?.resource ?? metadata?.facts?.resource) || 'storage';
    return NOTICE_SYMBOLS[type] || (type.startsWith('alliance') ? 'alliance' : 'info');
  }
  const noticeType = (type) => named(`social.notice_type.${type}`, type);

  function noticeContent(notice) {
    const address = noticeAddress(notice);
    const text = noticeText(notice);
    const title = `<strong dir="auto">${escapeHtml(noticeTitle(notice))}</strong>`;
    const join = notice.metadata?.event === 'joint_attack_invitation';
    return `<div class="report-text">${address ? `<a href="${escapeHtml(address)}" data-visit="${escapeHtml(notice.id)}">${title}</a>` : title}${text ? `<span dir="auto">${escapeHtml(text)}</span>` : ''}${join ? `<a class="button compact" href="${escapeHtml(address)}" data-visit="${escapeHtml(notice.id)}">${escapeHtml(t('gameplay.joint.join'))}</a>` : ''}</div>`;
  }

  function noticeReadButton(unread, title) {
    return unread.length ? `<button type="button" class="secondary compact-button" data-read="${escapeHtml(unread.map((notice) => notice.id).join())}" aria-label="${escapeHtml(t('social.notices.read_named', { title }))}">${escapeHtml(t('social.notices.read'))}</button>`
      : `<span class="notice-seen">${escapeHtml(t('social.notices.seen'))}</span>`;
  }

  function noticeActions(notice, archived) {
    const action = (name, label) => `<button type="button" class="link-button${name === 'delete' ? ' is-bad' : ''}" data-notice-action="${name}" aria-label="${escapeHtml(label + ' · ' + noticeTitle(notice))}">${escapeHtml(label)}</button>`;
    return `<div class="notice-actions">${archived
      ? action('restore', t('social.notices.restore')) + action('delete', t('social.notices.delete'))
      : action('archive', t('social.notices.archive'))}</div>`;
  }

  function noticeRow(notice, archived) {
    return `<li data-notice-id="${escapeHtml(notice.id)}" class="notice-row${notice.isRead ? '' : ' is-unread'}">
      <small>${escapeHtml(shortOf(notice.createdAt))}</small>${noticeContent(notice)}
      ${noticeReadButton(notice.isRead ? [] : [notice], noticeTitle(notice))}${noticeActions(notice, archived)}</li>`;
  }

  // Group in arrival order first. Sorting only the displayed summaries keeps
  // pagination cursors, live overlap checks and burst membership unchanged.
  function orderedNotices(notices, sort) {
    const entries = groupNotices(notices).map(({ items }) => {
      const first = items[0];
      const unread = items.filter((notice) => !notice.isRead);
      const subject = items.length > 1 ? t('social.notices.group', { count: items.length, type: noticeType(first.type) }) : noticeTitle(first);
      const priority = items.reduce((highest, item) => Math.max(highest, numeric(item.priority)), 0);
      return { items, unread, subject, priority, date: unixOf(first.createdAt), status: Number(!unread.length) };
    });
    const sign = sort.desc ? -1 : 1;
    const collator = new Intl.Collator(language, { numeric: true, sensitivity: 'base' });
    return entries.sort((a, b) => sign * (sort.key === 'subject' ? collator.compare(a.subject, b.subject) : a[sort.key] - b[sort.key]) || b.date - a.date);
  }

  function noticeEntry({ items, unread, priority, subject }, archived) {
    const first = items[0];
    const group = items.length > 1;
    const content = group ? `<details><summary><strong>${escapeHtml(subject)}</strong>${unread.length ? `<small>${escapeHtml(t('social.notices.group_unread', { count: unread.length }))}</small>` : ''}</summary><ul>${items.map(item => noticeRow(item, archived)).join('')}</ul></details>` : noticeContent(first);
    return `<tr${group ? '' : ` data-notice-id="${escapeHtml(first.id)}"`} class="${group ? 'notice-group ' : ''}${unread.length ? 'is-unread' : ''}">
      <th scope="row"><div class="notice-subject"><span class="order-icon${first.type === 'under_attack' || first.type === 'storage_full' ? ' is-bad' : ''}">${icon(noticeSymbol(first.type, first.metadata))}</span>${content}</div></th>
      <td>${escapeHtml(shortOf(first.createdAt))}</td>
      <td><span class="notice-priority${priority >= 4 ? ' is-bad' : ''}"><span class="sr-only">${escapeHtml(t('social.notices.priority'))} </span>${escapeHtml(formatNumber(priority))} / 5</span></td>
      <td>${unread.length ? `<span class="sr-only">${escapeHtml(t('social.messages.unread'))}</span>` : ''}${noticeReadButton(unread, subject)}${group ? '' : noticeActions(first, archived)}</td></tr>`;
  }

  function noticeTable(notices, sort, archived = false) {
    const columns = ['subject', 'date', 'priority', 'status'];
    const heading = (key) => {
      const direction = key === sort.key ? (sort.desc ? 'descending' : 'ascending') : '';
      const arrow = !direction ? '↕' : sort.desc ? '↓' : '↑';
      return `<th scope="col"${direction ? ` aria-sort="${direction}"` : ''}><button type="button" class="link-button" data-notice-sort="${key}">${escapeHtml(t(`social.notices.${key}`))} <span aria-hidden="true">${arrow}</span></button></th>`;
    };
    return `<table class="notice-table"><caption>${escapeHtml(t('social.notices.sort_hint'))}</caption>
      <thead><tr>${columns.map(heading).join('')}</tr></thead>
      <tbody class="notice-list">${orderedNotices(notices, sort).map(entry => noticeEntry(entry, archived)).join('')}</tbody></table>`;
  }

  // Use the server cursor unchanged: the displayed time has only second precision.
  // Refreshes usually need one request. After a burst, follow pages to the
  // previous list before joining the two so there cannot be a hole in between.
  async function noticePage(previous, mode, unread, current, search = '', archived = false) {
    const filters = (search ? '&search=' + id(search) : '') + (archived ? '&archived=true' : unread ? '&unreadOnly=true' : '');
    const rows = new Map();
    if (mode === 'older') previous.items.forEach((item) => rows.set(item.id, item));
    let before = mode === 'older' ? previous.nextCursor : null;
    const visited = new Set();
    while (current()) {
      visited.add(before);
      const limit = mode === 'reload' ? Math.min(100, Math.max(NOTICE_PAGE, previous.items.length - rows.size)) : NOTICE_PAGE;
      const page = await api(`/api/notifications?paged=true&limit=${limit}${filters}${before ? `&before=${id(before)}` : ''}`, { fresh: true });
      if (!current()) return;
      if (!Array.isArray(page?.items) || (page.nextCursor !== null && (!page.items.length || !page.nextCursor || visited.has(page.nextCursor)))) {
        throw new Error(t('shell.error.request_refused'));
      }
      page.items.forEach((item) => rows.set(item.id, item));
      before = page.nextCursor;
      if (!before || mode === 'older' || !previous.items.length) break;
      if (mode === 'reload') {
        if (rows.size >= previous.items.length) break;
      } else {
        const overlap = previous.items.findIndex((item) => item.id === page.items.at(-1).id);
        if (overlap < 0) continue;
        previous.items.slice(overlap + 1).forEach((item) => rows.set(item.id, item));
        before = previous.nextCursor;
        break;
      }
    }
    return { items: [...rows.values()], nextCursor: before };
  }

  // A read on another tab may change any previously loaded page. It must take
  // precedence over a simultaneous arrival, which only needs the newest rows.
  function watchNotices(load) {
    let timer;
    let pending;
    function schedule(mode) {
      if (pending !== 'reload') pending = mode;
      if (timer || document.hidden) return;
      timer = setTimeout(() => {
        timer = null;
        if (document.hidden) return;
        const next = pending;
        pending = null;
        load(next);
      }, 180);
    }
    const unsubscribe = realtime.on(event => {
      const type = event.data?.eventType || '';
      if (type === 'notification.created') schedule('live');
      else if (event.type === 'resync' || type.startsWith('notification.')) schedule('reload');
    });
    const visible = () => { if (!document.hidden) schedule('reload'); };
    document.addEventListener('visibilitychange', visible);
    // Cover a dropped feed or a server-side write without a realtime event.
    const check = setInterval(() => { if (!document.hidden) schedule('live'); }, 30000);
    return () => {
      unsubscribe();
      clearTimeout(timer);
      clearInterval(check);
      document.removeEventListener('visibilitychange', visible);
    };
  }

  async function loadNotifications(root) {
    const tabs = [['list', t('page.notifications')], ['choices', t('social.notices.choices')]];
    const chosen = wantedTab(root, tabs);
    root.innerHTML = `<section class="panel" id="browser-notifications" aria-label="${escapeHtml(t('account.browser.title'))}" data-browser-compact tabindex="-1" hidden></section>
      ${tabStrip(t('page.notifications'), tabs, chosen)}${tabPanel('list', chosen, `<section class="panel"><div class="mail-tools">
        <label class="notice-search">${escapeHtml(t('social.notices.search'))}<input type="search" data-notice-search maxlength="160" aria-controls="notification-list"></label>
        <label class="check-line"><input type="checkbox" data-notice-archive><span>${escapeHtml(t('social.notices.archived'))}</span></label>
        <label class="check-line"><input type="checkbox" id="only-unread"><span>${escapeHtml(t('social.notices.only_unread'))}</span></label><button type="button" class="secondary compact-button" data-read-all>${escapeHtml(t('social.notices.read_all'))}</button></div><div id="notification-list"></div><div class="notice-pager"><span role="status" aria-atomic="true" tabindex="-1"></span><button type="button" class="secondary" data-older aria-controls="notification-list" hidden>${escapeHtml(t('social.older'))}</button></div><div data-page-error></div></section>`)}${tabPanel('choices', chosen, '<section class="panel" id="notice-choices"></section>')}`;
    const list = $('#notification-list', root);
    const onlyUnread = $('#only-unread', root);
    const archive = $('[data-notice-archive]', root);
    const query = $('[data-notice-search]', root);
    const all = $('[data-read-all]', root);
    let search = '', debounce;

    const more = $('[data-older]', root);
    const status = $('.notice-pager [role="status"]', root);
    const problem = $('[data-page-error]', root);
    let history = { items: [], nextCursor: null };
    let sort = { key: 'date', desc: true };
    let revision = 0;
    let busy = false;
    let pending = null;
    let stopped = false;
    let auto = 0;
    // A group of hundreds can fit on a single screen. Stop after three
    // automatic pages until the player explicitly asks for more.
    const observer = globalThis.IntersectionObserver && new IntersectionObserver((entries) => {
      if (entries.at(-1).isIntersecting && !busy && !more.hidden && history.nextCursor && auto < 3) {
        auto += 1;
        load('older');
      }
    }, { rootMargin: '280px 0px' });
    root._stopNotices?.();
    const unwatch = watchNotices(load);
    root._refreshNotices = () => load('reload');
    root._stopNotices = () => {
      stopped = true;
      delete root._refreshNotices;
      clearTimeout(debounce);
      observer?.disconnect();
      unwatch();
    };
    whenLeft(root, root._stopNotices);

    function render(focusId) {
      const notices = history.items;
      const count = formatNumber(notices.length);
      pageHead.fill({ facts: [
        ['alerts', t('page.notifications'), count],
        ['messages', t('social.messages.unread'), formatNumber(notices.filter((notice) => !notice.isRead).length)]
      ] });
      const open = new Set($$('details[open] [data-notice-id]', list).map((node) => node.dataset.noticeId));
      const anchor = $$('.notice-list > tr', list).find((row) => row.getBoundingClientRect().bottom > 0);
      const key = anchor?.dataset.noticeId || $('[data-notice-id]', anchor || list)?.dataset.noticeId;
      const top = anchor?.getBoundingClientRect().top;
      list._focus = describeFocus(list);
      list.innerHTML = notices.length ? noticeTable(notices, sort, archive.checked)
        : emptyState(t(search ? 'social.notices.no_results' : archive.checked ? 'social.notices.empty_archive'
          : onlyUnread.checked ? 'social.notices.none_unread' : 'social.notices.none'));
      if (open.size) $$('details', list).forEach((node) => {
        node.open = $$('[data-notice-id]', node).some((row) => open.has(row.dataset.noticeId));
      });
      finish(list);
      if (key && top < 0) {
        const match = $(`[data-notice-id="${CSS.escape(key)}"]`, list)?.closest('.notice-list > tr');
        if (match) window.scrollBy(0, match.getBoundingClientRect().top - top);
      }
      status.textContent = notices.length ? [t('social.notices.loaded', { count }), history.nextCursor ? '' : t('social.notices.end')].join(' ').trim() : '';
      // Keyboard users should reach the first new item, even if it joined
      // an existing collapsed group, without tabbing back through the list.
      if (document.activeElement === more && focusId != null) {
        const row = $(`[data-notice-id="${CSS.escape(String(focusId))}"]`, list);
        const first = row?.closest('details:not([open])')?.querySelector('summary') || row;
        if (first) {
          first.tabIndex = first.tagName === 'SUMMARY' ? 0 : -1;
          first.focus({ preventScroll: true });
        }
      }
      if (!history.nextCursor && document.activeElement === more) status.focus({ preventScroll: true });
      more.hidden = !history.nextCursor;
    }

    async function load(mode) {
      if (stopped || !list.isConnected) return;
      if (busy) {
        if (mode !== 'older' && pending !== 'reload') pending = mode;
        return;
      }
      busy = true;
      const token = ++revision;
      const current = () => !stopped && list.isConnected && revision === token;
      observer?.disconnect();
      more.setAttribute('aria-disabled', 'true');
      problem.replaceChildren();
      list.setAttribute('aria-busy', 'true');
      if (mode !== 'live') status.textContent = t('gameplay.loading');
      try {
        const page = await noticePage(history, mode, onlyUnread.checked, current, search, archive.checked);
        if (!current()) return;
        if (mode === 'live' && JSON.stringify(history) === JSON.stringify(page)) {
          if (!more.hidden && auto < 3) observer?.observe(more);
          return;
        }
        const focusId = mode === 'older' ? page.items[history.items.length]?.id : null;
        history = page;
        render(focusId);
        if (!more.hidden && auto < 3) observer?.observe(more);
      } catch (error) {
        if (!current()) return;
        status.textContent = '';
        more.hidden = true;
        failure(problem, error, () => load(mode));
      } finally {
        if (current()) {
          busy = false;
          more.removeAttribute('aria-disabled');
          list.setAttribute('aria-busy', 'false');
          const next = pending;
          pending = null;
          if (next) load(next);
        }
      }
    }

    list.addEventListener('click', (event) => {
      const key = event.target.closest('[data-notice-sort]')?.dataset.noticeSort;
      if (key) {
        sort = { key, desc: key === sort.key ? !sort.desc : key === 'date' || key === 'priority' };
        render();
        $(`[data-notice-sort="${CSS.escape(key)}"]`, list)?.focus({ preventScroll: true });
        return;
      }
      const action = event.target.closest('[data-notice-action]');
      if (action) return withButtonLock(action, async () => {
        const key = action.closest('[data-notice-id]').dataset.noticeId;
        const item = history.items.find(row => String(row.id) === key);
        if (!item) return;
        try {
          switch (action.dataset.noticeAction) {
            case 'archive': await send(`/api/notifications/${id(key)}/archive`); break;
            case 'restore': await send(`/api/notifications/${id(key)}/restore`); break;
            case 'delete':
              if (!await confirmAction({ title: t('social.notices.delete'), text: t('social.notices.confirm', { title: noticeTitle(item) }),
                confirm: t('social.notices.delete'), danger: true }) || stopped) return;
              await send(`/api/notifications/${id(key)}/delete`);
              break;
            default: return;
          }
          shell.refreshUnread();
          if (!stopped && document.activeElement === document.body) status.focus({ preventScroll: true });
          load('reload');
        } catch (error) {
          if (action.dataset.noticeAction === 'delete' && error.status === 409) {
            notify({ tone: 'danger', id: 'notices', text: t('social.notices.receipt_pending') });
          } else tellRefusal(error, 'notices');
        }
      });
      const button = event.target.closest('[data-read]');
      if (button) return withButtonLock(button, async () => {
        try {
          const ids = button.dataset.read.split(',');
          for (let start = 0; start < ids.length; start += 6) {
            await Promise.all(ids.slice(start, start + 6).map((notice) => send(`/api/notifications/${id(notice)}/read`)));
          }
        } catch (error) { tellRefusal(error, 'notices'); }
        shell.refreshUnread();
        load('reload');
      });
      // Opening what a notice is about is reading it. The request outlives the page.
      const link = event.target.closest('[data-visit]');
      if (link) fetch(`${apiPrefix}/api/notifications/${id(link.dataset.visit)}/read`, { method: 'POST', credentials: 'same-origin', keepalive: true, headers: { 'Content-Type': 'application/json' }, body: '{}' }).catch(() => {});
    });
    keepTab(root);
    more.addEventListener('click', () => {
      if (busy || !history.nextCursor) return;
      auto = 0;
      load('older');
    });
    function filter() {
      clearTimeout(debounce);
      search = query.value.trim();
      onlyUnread.closest('label').hidden = archive.checked;
      all.hidden = archive.checked || !!search;
      history = { items: [], nextCursor: null };
      list.replaceChildren();
      more.hidden = true;
      busy = false;
      pending = null;
      auto = 0;
      load('initial');
    }
    onlyUnread.addEventListener('change', filter);
    archive.addEventListener('change', filter);
    query.addEventListener('input', event => {
      clearTimeout(debounce);
      all.hidden = archive.checked || !!query.value.trim();
      if (!event.isComposing && query.value.trim() !== search) debounce = setTimeout(filter, 250);
    });
    query.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) filter();
    });
    wireDeeds(root, '[data-read-all]', async () => { await send('/api/notifications/read-all'); shell.refreshUnread(); return t('social.notices.all_read'); }, () => load('reload'));
    const choices = $('#notice-choices', root);
    browserPreference($('#browser-notifications', root), allowed => {
      choices.dataset.browserAllowed = String(allowed);
      choices.refreshColumns?.();
      for (const input of $$('[data-way="browser"]', choices)) {
        input.disabled = !allowed || input.hasAttribute('data-saving');
      }
    });
    showNoticeChoices(choices);
    await load('initial');
    root.setAttribute('aria-busy', 'false');
  }

  // --- How a player is told -----------------------------------------------------------

  const NOTICE_WAYS = ['inApp', 'sound', 'browser', 'email', 'sms'];

  async function showNoticeChoices(target) {
    const reload = () => showNoticeChoices(target);
    loading(target, t('gameplay.loading'));
    try {
      const choices = await api('/api/notifications/preferences', { fresh: true });
      const groups = [...new Set(choices.map((choice) => choice.group))];
      const box = (choice, way) => `<input type="checkbox" data-type="${escapeHtml(choice.type)}" data-way="${way}"${way === 'browser' && target.dataset.browserAllowed !== 'true' ? ' disabled' : ''} aria-label="${escapeHtml(t('social.notices.way_of', { way: t(`social.notices.way_${way}`), type: noticeType(choice.type) }))}"${choice[way] ? ' checked' : ''}${way === 'inApp' && choice.mandatory ? refusal(t('tooltips.notice_fixed')) : ''}>`;
      target.innerHTML = `${panelHead(t('social.notices.choices'))}<p><a href="/account/notifications">${escapeHtml(t('account.notify.preset.title'))}</a> · <a href="/account/notifications#browser-notifications">${escapeHtml(t('account.browser.title'))}</a></p><p>${escapeHtml(t('social.notices.choices_text'))}</p>${channelColumns()}${groups.map((group) => channelColumns(group, named(`social.notice_group.${group}`, group)) + dataTable({
        caption: named(`social.notice_group.${group}`, group), rows: choices.filter((choice) => choice.group === group), empty: '', columns: [
          { label: t('social.notices.kind'), html: (choice) => `${escapeHtml(noticeType(choice.type))}${choice.mandatory ? ` <small>${escapeHtml(t('social.notices.always'))}</small>` : ''}` },
          ...NOTICE_WAYS.map((way) => ({ label: t(`social.notices.way_${way}`), html: (choice) => box(choice, way) })),
          { label: t('social.notices.from_priority'), html: (choice) => `<select data-type="${escapeHtml(choice.type)}" data-way="minPriority" aria-label="${escapeHtml(t('social.notices.way_of', { way: t('social.notices.from_priority'), type: noticeType(choice.type) }))}">${[1, 2, 3, 4, 5].map((level) => `<option value="${level}"${level === choice.minPriority ? ' selected' : ''}>${escapeHtml(t(`social.priority.${level}`))}</option>`).join('')}</select>` }
        ]
      })).join('')}<div data-choice-feedback><p class="form-feedback" role="status"></p></div>`;
      const inputs = $$('[data-way]', target);
      target.refreshColumns = wireChannelColumns(target, () => choices,
        channel => !!$('[data-saving]', target) || (channel === 'browser' && target.dataset.browserAllowed !== 'true'), async change => {
          const editable = inputs.filter(input => !input.disabled && input.getAttribute('aria-disabled') !== 'true');
          editable.forEach(input=>{input.disabled=true;input.dataset.saving='';});
          try {
            const updated = await api('/api/notifications/preferences', {method:'PUT',body:jsonBody(change)});
            for (const row of choices) Object.assign(row,updated.find(item=>item.type===row.type));
            for (const item of inputs) {
              const row = choices.find(choice=>choice.type===item.dataset.type);
              if (item.type === 'checkbox') item.checked = row[item.dataset.way];
              else item.value = row.minPriority;
            }
          } finally {
            editable.forEach(input=>{delete input.dataset.saving;input.disabled=input.dataset.way==='browser' && target.dataset.browserAllowed!=='true';});
          }
        });
      inputs.forEach((input) => input.addEventListener('change', async () => {
        const { type, way } = input.dataset;
        const isBox = input.type === 'checkbox';
        const before = choices.find((choice) => choice.type === type);
        const undo = () => { if (isBox) input.checked = Boolean(before[way]); else input.value = before[way]; };
        const value = isBox ? input.checked : numeric(input.value);
        input.disabled = true;
        input.dataset.saving = '';
        target.refreshColumns();
        try {
          await api(`/api/notifications/preferences/${id(type)}`, { method: 'PUT', body: jsonBody({ [way]: value }) });
          before[way] = value;
          feedback($('[data-choice-feedback]', target), t('social.notices.saved'));
        } catch (error) { undo(); feedback($('[data-choice-feedback]', target), reasonOf(error), true); }
        delete input.dataset.saving;
        input.disabled = way === 'browser' && target.dataset.browserAllowed !== 'true';
        target.refreshColumns();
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

  function previewNotices(items) {
    if (!items.length) return emptyState(t('social.notices.none'));
    return `<ul>${items.slice(0, 5).map(item => `<li class="${item.isRead ? '' : 'is-unread'}">
      <span class="order-icon${item.priority >= 4 || item.type === 'storage_full' ? ' is-bad' : ''}">${icon(noticeSymbol(item.type, item.metadata))}</span>
      <div>${noticeContent(item)}<div class="notice-preview-meta"><small>${escapeHtml(shortOf(item.createdAt))}</small>
      ${noticeReadButton(item.isRead ? [] : [item], noticeTitle(item))}</div></div></li>`).join('')}</ul>`;
  }

  function wireNoticePreview() {
    const bell = $('#alerts-link');
    if (!bell) return;
    let dismiss;
    const leave = () => dismiss?.();
    function sync() {
      if (keyboardNavigation.notificationPopup()) bell.setAttribute('aria-expanded', String(!!dismiss));
      else {
        dismiss?.(true);
        bell.removeAttribute('aria-expanded');
      }
    }
    sync();
    document.addEventListener('notificationpopupchange', sync);
    bell.addEventListener('click', event => {
      if (!keyboardNavigation.notificationPopup() || event.defaultPrevented || event.button ||
          event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      if (dismiss) return dismiss(true);
      const panel = document.createElement('section');
      panel.className = 'notice-preview';
      panel.id = 'notice-preview';
      panel.setAttribute('aria-labelledby', 'notice-preview-title');
      panel.innerHTML = `<div class="dialog-heading"><h2 id="notice-preview-title">${escapeHtml(t('shell.alerts'))}</h2>
        <button type="button" class="tool" data-close aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></div>
        <div data-preview-list>${escapeHtml(t('gameplay.loading'))}</div>
        <div role="status"></div>
        <div class="notice-preview-links">
          <button type="button" class="secondary" data-preview-read-all disabled>${escapeHtml(t('social.notices.read_all'))}</button>
          <a class="button" href="/notifications">${escapeHtml(t('shell.all_notifications'))}</a></div>`;
      // Keep Tab order continuous from the bell, through the list to the account menu.
      bell.after(panel);
      bell.setAttribute('aria-expanded', 'true');
      bell.setAttribute('aria-controls', panel.id);
      const list = $('[data-preview-list]', panel);
      const status = $('[role="status"]', panel);
      const all = $('[data-preview-read-all]', panel);
      const close = $('[data-close]', panel);
      let revision = 0, last, pending;
      async function refresh() {
        const mine = ++revision;
        if (pending) {
          await pending;
          if (!panel.isConnected || mine !== revision) return;
        }
        pending = readPreview(mine);
        await pending;
        if (mine === revision) pending = null;
      }
      async function readPreview(mine) {
        try {
          const page = await api('/api/notifications?paged=true&limit=5', { fresh: true });
          if (revision !== mine || !panel.isConnected) return;
          const html = previewNotices(page.items);
          if (status.contains(document.activeElement)) close.focus({ preventScroll: true });
          status.textContent = '';
          if (html !== last) {
            const focused = document.activeElement;
            const key = list.contains(focused) && (focused.dataset.read || focused.dataset.visit);
            const field = focused?.dataset.read ? 'read' : 'visit';
            list.innerHTML = last = html;
            if (key) ($(`[data-${field}="${CSS.escape(key)}"]`, list) || $(`[data-visit="${CSS.escape(key)}"]`, list) || close).focus({ preventScroll: true });
          }
          // Older unread items can exist outside the five displayed here.
          let unread = page.items.some(item => !item.isRead);
          if (!unread && page.nextCursor) {
            const count = await api('/api/notifications/unread-count', { fresh: true });
            if (revision !== mine || !panel.isConnected) return;
            unread = Number(count?.unreadCount ?? count?.count ?? count) > 0;
          }
          if (!unread && document.activeElement === all) $('.notice-preview-links a', panel).focus({ preventScroll: true });
          all.disabled = !unread;
        } catch (_) {
          if (revision !== mine || !panel.isConnected) return;
          if (!last) list.textContent = '';
          all.disabled = true;
          status.innerHTML = `${escapeHtml(t('shell.view.failed'))} <button type="button" class="link-button" data-retry>${escapeHtml(t('shell.view.retry'))}</button>`;
        }
      }
      const stop = watchNotices(refresh);
      const listeners = new AbortController();
      const { signal } = listeners;
      dismiss = restore => {
        listeners.abort();
        stop();
        panel.remove();
        bell.removeAttribute('aria-controls');
        bell.setAttribute('aria-expanded', 'false');
        dismiss = null;
        if (restore) bell.focus({ preventScroll: true });
      };
      const outside = e => {
        if (!panel.contains(e.target) && !bell.contains(e.target)) leave();
      };
      document.addEventListener('pointerdown', outside, { signal, capture: true });
      document.addEventListener('focusin', outside, { signal });
      document.addEventListener('keydown', e => {
        if (e.key === 'Escape' && !e.defaultPrevented) {
          e.preventDefault();
          dismiss(true);
        }
      }, { signal });
      window.addEventListener('pagehide', leave, { signal });
      whenLeft(bell, leave);
      panel.addEventListener('click', e => {
        if (e.target.closest('[data-close]')) return dismiss(true);
        if (e.target.closest('[data-retry]')) return refresh();
        const button = e.target.closest('[data-read], [data-preview-read-all]');
        const link = e.target.closest('a[href]');
        if (link) {
          // Let the page router handle the link before removing it.
          setTimeout(() => { if (panel.isConnected) leave(); }, 0);
          if (!link.dataset.visit) return;
        }
        if (!link && !button) return;
        const mark = async () => {
          try {
            if (button === all) await send('/api/notifications/read-all');
            else await send(`/api/notifications/${id(button?.dataset.read || link.dataset.visit)}/read`);
            shell.refreshUnread();
            $('[data-view="notifications"]')?._refreshNotices?.();
            if (panel.isConnected) await refresh();
          } catch (error) {
            if (panel.isConnected) status.textContent = t('shell.error.request_refused');
            else tellRefusal(error, 'notices');
          }
        };
        if (button) withButtonLock(button, mark);
        else mark();
      });
      if (!event.detail) close.focus({ preventScroll: true });
      refresh();
    });
  }

  const noticeAlerts = (() => {
    let last = null;
    let timer = 0;
    let reading = false, pending = false, stopped = false;
    const newest = async () => { const answer = await captureApi('/api/notifications?limit=20&unreadOnly=true', { fresh: true }); return answer.ok ? answer.value : null; };
    const load = async () => {
      const answer = await captureApi('/api/notifications/preferences', { fresh: true });
      return answer.ok ? new Map(answer.value.map(choice => [choice.type, choice])) : null;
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
      if (stopped || !list) return;
      // By time: a universe that moves to another database gets numbers from another range there.
      const from = last;
      last = { at: Math.max(from?.at ?? 0, ...list.map((notice) => unixOf(notice.createdAt))), told: new Set([...from?.told ?? [], ...list.map((notice) => notice.id)].slice(-100)) };
      const recent = list.filter((notice) => (from ? unixOf(notice.createdAt) >= from.at && !from.told.has(notice.id) : serverNow() / 1000 - unixOf(notice.createdAt) < 30));
      recent.filter((notice) => ['incoming_attack', 'incoming_missiles'].includes(notice.metadata?.event)).forEach(announceAttack);
      if (!wanted) return;
      const fresh = recent.filter((notice) => notice.priority >= numeric(wanted.get(notice.type)?.minPriority));
      if (fresh.some((notice) => wanted.get(notice.type)?.sound)) { try { playTone(); } catch (_) { /* no audio device */ } }
      const alerts = fresh.filter((notice) => wanted.get(notice.type)?.browser);
      if (alerts.length) await browserAlerts.deliver(alerts);
    }
    return {
      start() {
        // A continuous stream must not postpone attack warnings indefinitely.
        const flush = async () => {
          timer = 0;
          if (reading || stopped) return;
          reading = true;
          try {
            do {
              pending = false;
              await tell();
            } while (pending && !timer && !stopped);
          } finally { reading = false; }
        };
        const unsubscribe = realtime.on(event => {
          if (stopped || event.data?.eventType !== 'notification.created') return;
          pending = true;
          if (!timer) timer = window.setTimeout(flush, 500);
        });
        signedOutHandlers.add(() => {
          stopped = true;
          window.clearTimeout(timer);
          unsubscribe();
        });
      }
    };
  })();

