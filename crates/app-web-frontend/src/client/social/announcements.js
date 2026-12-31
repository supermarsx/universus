// --- Announcements and the current universe's published rules ---------------
  const universeFeedPath = '/api/universe-feed';
  let feedRevision = 0;

  function announcementBadge(unread) {
    const count = numeric(unread);
    for (const link of $$('a.nav-link[href="/announcements"]')) {
      let badge = $('.nav-unread', link);
      if (!count) { badge?.remove(); continue; }
      if (!badge) {
        badge = document.createElement('span');
        badge.className = 'nav-unread';
        link.append(badge);
      }
      badge.innerHTML = `<span aria-hidden="true">${count > 99 ? '99+' : formatNumber(count)}</span><span class="sr-only"> ${escapeHtml(t('social.notices.group_unread', { count }))}</span>`;
    }
  }

  function announcementPins(pins = []) {
    const deck = $('header.deck');
    if (!deck || meta('staff-view')) return;
    let tray = $('#announcement-pins');
    if (!pins.length) {
      tray?._observer?.disconnect();
      tray?.remove();
      document.documentElement.style.removeProperty('--pinned-top');
      return;
    }
    const key = JSON.stringify(pins);
    if (tray?._key === key) return;
    if (!tray) {
      tray = document.createElement('aside');
      tray.id = 'announcement-pins';
      tray.setAttribute('aria-label', t('page.announcements'));
      tray.setAttribute('aria-live', 'polite');
      deck.after(tray);
      const syncSize = () => {
        if (!tray.isConnected) return;
        tray.style.top = `${deck.getBoundingClientRect().bottom}px`;
        document.documentElement.style.setProperty('--pinned-top', `${deck.getBoundingClientRect().bottom + tray.offsetHeight}px`);
      };
      tray._observer = new ResizeObserver(syncSize);
      tray._observer.observe(deck);
      tray._observer.observe(tray);
      tray.addEventListener('click', event => {
        const button = event.target.closest('[data-dismiss-pin]');
        if (!button || signedOut) return;
        withButtonLock(button, async () => {
          ++feedRevision;
          try {
            const answer = await send(universeFeedPath + '/read', { ids: [button.dataset.dismissPin], dismiss: true });
            if (signedOut) return;
            ++feedRevision;
            announcementBadge(answer.unread);
            announcementPins(answer.pins);
            const view = $('[data-view="announcements"]');
            if (view) await view._refreshFeed?.();
            ($('#announcement-pins button') || $('#alerts-link'))?.focus({ preventScroll: true });
          } catch (error) { tellRefusal(error, 'announcements'); }
        });
      });
    }
    tray._key = key;
    tray.innerHTML = pins.map(pin => `<div>${icon('info')}<span dir="auto">${escapeHtml(announcementMessage(pin.message))}</span>
      ${pin.dismissible ? `<button type="button" class="tool" data-dismiss-pin="${escapeHtml(pin.id)}" aria-label="${escapeHtml(t('shell.notice.dismiss'))}">${icon('close')}</button>` : ''}</div>`).join('');
  }

  // Fetch the count and visible pins away from the feed. A late count must not undo a read.
  function watchAnnouncements() {
    if (!$('a.nav-link[href="/announcements"]')) return;
    let timer;
    async function sync() {
      if (document.hidden || signedOut) return;
      const root = $('[data-view="announcements"]');
      if (root) return root._refreshFeed?.();
      const request = ++feedRevision;
      const result = await captureApi(universeFeedPath + '/unread', { fresh: true });
      if (request === feedRevision && result.ok) {
        announcementBadge(result.value.unread);
        announcementPins(result.value.pins);
      }
    }
    const stop = realtime.on(event => {
      if (event.type !== 'resync' && !/^(universe|notification|event)\./.test(event.data?.eventType || '')) return;
      if (!timer) timer = setTimeout(() => { timer = null; sync(); }, 600);
    });
    document.addEventListener('visibilitychange', sync);
    const interval = setInterval(sync, 45000);
    signedOutHandlers.add(() => {
      ++feedRevision;
      announcementPins();
      clearTimeout(timer);
      clearInterval(interval);
      document.removeEventListener('visibilitychange', sync);
      stop();
    });
    sync();
  }

  function announcementMessage(value) {
    if (typeof value === 'string') return value;
    return localText(value) || Object.values(value || {}).find(text => typeof text === 'string' && text.trim()) || '';
  }

  function announcementCard(item, writable) {
    const kind = ({
      signup: t('social.feed.signup'), merge: t('social.notice_type.universe_merged'),
      maintenance: t('social.feed.maintenance'), event: t('social.feed.event'), upcoming: t('social.feed.upcoming')
    })[item.kind] || t('social.feed.announcement');
    const launch = item.kind === 'launch';
    const title = announcementMessage(item.title) || kind;
    const copy = announcementMessage(item.message);
    const mark = item.unread && writable
      ? `<button type="button" class="secondary compact-button" data-feed-read="${escapeHtml(item.id)}" aria-label="${escapeHtml(t('social.notices.read_named', { title }))}">${escapeHtml(t('social.notices.read'))}</button>` : '';
    return `<article class="panel feed-item${item.unread ? ' is-unread' : ''}" data-entry="${escapeHtml(item.id)}" tabindex="-1">
      <header>${icon(item.kind === 'event' || item.kind === 'upcoming' ? 'star' : 'info')}<h3 dir="auto">${escapeHtml(title)}</h3>
        ${item.unread ? statusChip(t('social.messages.unread'), 'good') : ''}</header>
      ${copy ? `<p class="feed-copy" dir="auto">${escapeHtml(copy)}</p>` : ''}
      ${item.condition ? eventRequirement(item.condition) : ''}
      ${item.ruleChanges ? registrationRules(item) : ''}
      <footer>${launch ? `<span>${escapeHtml(t('public.intro.upcoming'))}</span>` : title !== kind ? `<span>${escapeHtml(kind)}</span>` : ''}
        ${item.kind === 'upcoming' ? `<span>${escapeHtml(t('social.feed.starts'))} ${moment(item.startsAt)}</span>` : item.startsAt != null ? moment(item.startsAt) : ''}
        ${item.endsAt != null ? `<span>${escapeHtml(launch ? t('public.rules.launch') : t('social.feed.until'))} ${moment(item.endsAt)}</span>` : item.kind === 'event' || item.kind === 'upcoming' ? `<span>${escapeHtml(t('social.events.no_end'))}</span>` : ''}
        ${mark}</footer></article>`;
  }

  async function loadAnnouncements(root) {
    ++feedRevision;
    const writable = !meta('staff-view');
    const tabs = [['feed', t('page.announcements')], ['rules', t('public.rules.title')]];
    const chosen = wantedTab(root, tabs);
    root.innerHTML = `${tabStrip(t('page.announcements'), tabs, chosen)}
      <div class="feed-heading"><h2 dir="auto"></h2>
        <button type="button" class="secondary compact-button" data-feed-refresh>${icon('refresh')}${escapeHtml(t('shell.view.refresh'))}</button></div>
      <div data-feed-problem></div>
      ${tabPanel('feed', chosen, `<div class="feed-tools"><span role="status" data-feed-count></span>
        <button type="button" class="secondary compact-button" data-feed-all hidden>${escapeHtml(t('social.notices.read_all'))}</button></div>
        <div class="feed-list"></div>`)}
      ${tabPanel('rules', chosen, '<div class="panel feed-rules"></div>')}`;
    keepTab(root);
    const list = $('.feed-list', root), rules = $('.feed-rules', root);
    const all = $('[data-feed-all]', root), problem = $('[data-feed-problem]', root);
    const refresh = $('[data-feed-refresh]', root);
    let stopped = false, writing = false, revision = 0, records = [], lastFeed, lastRules;
    const active = () => !stopped && root.isConnected && !signedOut;

    function display(feed) {
      const { universe, unread, announcements } = feed;
      if (writable) { announcementBadge(unread); announcementPins(feed.pins); }
      $('.feed-heading h2', root).textContent = universe.name;
      $('[data-feed-count]', root).textContent = t('social.notices.group_unread', { count: unread });
      const rulesKey = JSON.stringify([universe, feed.conduct, feed.languageRule]);
      if (rulesKey !== lastRules) {
        const open = $$('details', rules).filter(node => node.open).map(node => $('summary', node).textContent);
        const focus = $$('summary', rules).indexOf(document.activeElement);
        const code = ['', 'en', 'de', 'es', 'fr', 'it', 'pt'][feed.languageRule];
        const required = code && new Intl.DisplayNames(document.documentElement.lang || undefined, { type: 'language' }).of(code);
        rules.innerHTML = (required || feed.conduct ? `<h3>${escapeHtml(t('gameplay.sit.rules'))}</h3>
          ${required ? `<p>${escapeHtml(t('page.chat'))} · ${required}</p>` : ''}
          <p>${escapeHtml(feed.conduct || '').replaceAll('\n','<br>')}</p>` : '') +
          `<details class="signup-rules" open>${registrationRules(universe)}</details>`;
        for (const node of $$('details details', rules)) node.open = open.includes($('summary', node).textContent);
        $$('summary', rules)[focus]?.focus({ preventScroll: true });
        lastRules = rulesKey;
      }
      const signature = JSON.stringify(announcements);
      if (lastFeed === signature) return;
      const focus = document.activeElement?.closest('[data-entry]')?.dataset.entry;
      const onAll = document.activeElement === all;
      lastFeed = signature;
      records = announcements;
      all.hidden = !writable || !records.some(item => item.unread);
      list.innerHTML = records.map(item => announcementCard(item, writable)).join('')
        || `<p class="panel" role="status">${escapeHtml(t('social.feed.empty'))}</p>`;
      if (focus) {
        const article = $$('[data-entry]', list).find(node => node.dataset.entry === focus);
        (article?.querySelector('button') || article || refresh).focus({ preventScroll: true });
      } else if (onAll && all.hidden) refresh.focus({ preventScroll: true });
    }

    async function update() {
      if (!active() || writing) return;
      const request = ++revision;
      list.setAttribute('aria-busy', 'true');
      try {
        const data = await api(universeFeedPath, { fresh: true });
        if (active() && request === revision) {
          problem.replaceChildren();
          display(data);
        }
      } catch (error) {
        if (!active() || request !== revision) return;
        if ([401, 403, 410].includes(error.status)) {
          list.replaceChildren(); rules.replaceChildren(); records = []; all.hidden = true;
          lastRules = lastFeed = undefined;
          $('.feed-heading h2', root).textContent = '';
          $('[data-feed-count]', root).textContent = '';
          announcementBadge(0);
          announcementPins();
        }
        failure(problem, error, update);
      } finally {
        if (active() && request === revision) {
          list.setAttribute('aria-busy', 'false');
          finish(root);
        }
      }
    }

    async function mark(button, one) {
      if (!writable || writing || !active()) return;
      const ids = records.filter(item => item.unread && (one === undefined || one === item.id)).map(item => item.id);
      if (!ids.length) return;
      writing = true;
      ++revision;
      await withButtonLock(button, async () => {
        try {
          // A new announcement during confirmation stays unread.
          for (let start = 0; start < ids.length && active(); start += 250) {
            const answer = await send(universeFeedPath + '/read', { ids: ids.slice(start, start + 250) });
            if (active()) announcementBadge(answer.unread);
          }
        } catch (error) { if (active()) tellRefusal(error, 'announcements'); }
        finally { writing = false; await update(); }
      });
    }
    all.addEventListener('click', () => mark(all));
    list.addEventListener('click', event => {
      const button = event.target.closest('[data-feed-read]');
      if (button) mark(button, button.dataset.feedRead);
    });
    refresh.addEventListener('click', () => withButtonLock(refresh, update));
    root._refreshFeed = update;
    whenLeft(root, () => { stopped = true; delete root._refreshFeed; });
    await update();
  }
