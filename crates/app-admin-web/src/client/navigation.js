  // Keep the authenticated shell. Every page still goes through the server's
  // access checks and gets a new set of view closures, including draft state.
  function mountStaffView() {
    const root = $('#content [data-view]');
    views.clear();
    page = null;
    if (!root) return;
    page = { root, original: root.cloneNode(true) };
    registerStaffViews(page);
    page.load = views.get(root.dataset.view)?.load;
    return page.load?.(root);
  }

  let pendingVisit;
  let shownPath = location.pathname + location.search;

  // Build from the authorized menu. No extra request or saved search terms.
  function startPagePicker() {
    const picker = $('#page-picker');
    if (!picker) return;
    const search = $('input', picker);
    const results = $('nav', picker);
    const simplify = value => value.normalize('NFD').replace(/\p{M}/gu, '').toLocaleLowerCase();
    const show = () => {
      const terms = simplify(search.value.trim()).split(/\s+/);
      results.replaceChildren();
      for (const link of $$('.rail .nav-group a')) {
        const group = link.closest('ul').previousElementSibling.textContent;
        const words = simplify(group + ' ' + link.textContent + ' ' + link.pathname.slice(apiPrefix.length));
        if (!terms.every(term => words.includes(term))) continue;
        const entry = link.cloneNode(true);
        entry.classList.remove('nav-link');
        const context = document.createElement('small');
        context.textContent = group;
        entry.append(context);
        results.append(entry);
      }
      $('[role="status"]', picker).hidden = !!results.childElementCount;
      results.scrollTop = 0;
    };
    const open = () => {
      if (signedOut || $('dialog[open]')) return;
      search.value = '';
      show();
      picker.showModal();
      search.focus();
    };
    $('#find-page').addEventListener('click', open);
    document.addEventListener('keydown', event => {
      if (!(event.metaKey || event.ctrlKey) || event.altKey || event.key.toLowerCase() !== 'k') return;
      if ($('dialog[open]')) return;
      event.preventDefault();
      open();
    });
    search.addEventListener('input', show);
    picker.addEventListener('keydown', event => {
      if (event.key === 'Enter' && event.target === search && !event.isComposing) {
        event.preventDefault();
        $('a', results)?.click();
      }
      if (!['ArrowDown', 'ArrowUp'].includes(event.key)) return;
      event.preventDefault();
      const items = [search, ...$$('a', results)];
      const offset = event.key === 'ArrowDown' ? 1 : -1;
      items[(items.indexOf(event.target) + offset + items.length) % items.length].focus();
    });
    $('[data-close]', picker).addEventListener('click', () => picker.close());
  }

  function startNavigation() {
    startStaffRoutes();
    startPagePicker();
    signedOutHandlers.add(() => pendingVisit?.abort());
    document.addEventListener('click', (event) => {
      if (event.defaultPrevented || event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey || signedOut) return;
      const link = event.target.closest('a[href]');
      if (!link || link.hasAttribute('download') || (link.target && link.target !== '_self')) return;
      const url = cleanStaffAddress(new URL(link.href));
      if (url.origin !== location.origin || link.getAttribute('href').startsWith('#')) return;
      if (url.hash && url.pathname === location.pathname && url.search === location.search) return;
      const path = staffAddress(url).pathname;
      const known = $$('.rail a, #account-menu a, .deck .brand').some((item) => item.pathname === path);
      if (!known && !path.startsWith(apiPrefix + '/guide/')) return;
      event.preventDefault();
      if (!pendingVisit && !url.hash && url.pathname + url.search === location.pathname + location.search) {
        link.closest('dialog[open]')?.close();
        return;
      }
      visitStaffPage(url, 'push');
    });
    window.addEventListener('popstate', () => {
      if (signedOut || (shownPath === location.pathname + location.search && !pendingVisit)) return;
      visitStaffPage(new URL(location.href), 'back');
    });
  }

  async function visitStaffPage(url, mode) {
    url = cleanStaffAddress(url);
    pendingVisit?.abort();
    const visit = new AbortController();
    pendingVisit = visit;
    const main = $('#main');
    const timer = setTimeout(() => visit.abort('timeout'), 20000);
    main.classList.add('changing-page');
    try {
      const response = await fetch(url, { credentials: 'same-origin', cache: 'no-store', signal: visit.signal });
      if (signedOut || pendingVisit !== visit) return;
      if (response.status >= 500 || response.status === 429) throw requestError(response.status);
      const doc = new DOMParser().parseFromString(await response.text(), 'text/html');
      if (signedOut || pendingVisit !== visit) return;
      const incoming = $('#content', doc);
      const value = (name) => $('meta[name="' + name + '"]', doc)?.content || '';
      // A different session, language, or permission set needs its own shell.
      if (!response.ok || response.redirected || !incoming || !doc.body.classList.contains('app')
          || doc.documentElement.lang !== language || value('api-prefix') !== apiPrefix
          || value('permissions') !== meta('permissions') || value('game-url') !== meta('game-url')
          || $('.menu-name', doc)?.textContent !== $('.menu-name')?.textContent) {
        location.assign(url.href);
        return;
      }
      clearTimeout(timer);
      $$('dialog[open]').forEach((dialog) => dialog.close());
      if (mode === 'push' && url.href !== location.href) {
        history.replaceState({ ...history.state, scrollTop: window.scrollY }, '');
        history.pushState(null, '', url.href);
      } else if (mode === 'replace') history.replaceState(null, '', url.href);
      pagesLeft += 1;
      shownPath = location.pathname + location.search;
      sessionTimes.learn(value('session-idle'), value('session-ends'));
      document.title = doc.title;
      const active = $('a.nav-link[aria-current="page"]', doc)?.pathname;
      $$('a.nav-link').forEach((link) => {
        link.classList.toggle('active', link.pathname === active);
        if (link.pathname === active) link.setAttribute('aria-current', 'page');
        else link.removeAttribute('aria-current');
      });
      let loadingView;
      await crossfade(() => {
        if (pendingVisit !== visit || signedOut) return;
        $('#main > h1')?.remove();
        const heading = $('#main > h1', doc);
        if (heading) $('#content').before(heading);
        $('#content').replaceWith(incoming);
        incoming.focus({ preventScroll: true });
        window.scrollTo(0, 0);
        loadingView = mountStaffView();
        return loadingView;
      });
      await loadingView;
      if (pendingVisit !== visit || signedOut) return;
      if (url.hash) document.getElementById(decodeURIComponent(url.hash.slice(1)))?.scrollIntoView();
      else if (mode === 'back' && history.state?.scrollTop) window.scrollTo(0, history.state.scrollTop);
    } catch (error) {
      if (pendingVisit !== visit || signedOut) return;
      if (mode === 'back' && shownPath !== location.pathname + location.search) return location.replace(url.href);
      const reason = requestError(0, navigator.onLine ? 'unreachable' : 'offline');
      notify({ tone: 'danger', text: error.status ? error.message : reason.message });
    } finally {
      clearTimeout(timer);
      if (pendingVisit === visit) {
        pendingVisit = null;
        main.classList.remove('changing-page');
      }
    }
  }
