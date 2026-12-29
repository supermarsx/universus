  // Page routes only. API URLs, sign-in, filters and free text never enter the codec.
  function validStaffPart(name, value) {
    if (name === 'tab' || name === 'list') return /^[a-z][a-z0-9_-]{0,63}$/.test(value);
    if (name === 'shard') return /^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$/.test(value);
    return /^[1-9][0-9]{0,18}$/.test(value);
  }

  function staffPageParts(url) {
    if (url.origin !== location.origin || !url.pathname.startsWith(apiPrefix + '/')) return [];
    const [page, ...parts] = url.pathname.slice(apiPrefix.length + 1).split('/');
    return Object.hasOwn(staffRoutes, page) ? [page, ...parts] : [];
  }

  function staffAddress(url = new URL(location.href)) {
    const [pageName, ...parts] = staffPageParts(url);
    if (!pageName || !parts.length) return url;
    for (const route of staffRoutes[pageName]) {
      const keys = route.split(' ');
      if (keys.length !== parts.length || !keys.every((key, i) => validStaffPart(key, parts[i]))) continue;
      const base = new URL(url.href);
      base.pathname = apiPrefix + '/' + pageName;
      keys.forEach((key, i) => base.searchParams.set(key, parts[i]));
      return base;
    }
    return url;
  }

  function cleanStaffAddress(url) {
    const [pageName, ...parts] = staffPageParts(url);
    if (!pageName || parts.length || !url.search) return url;
    const params = url.searchParams;
    for (const route of staffRoutes[pageName]) {
      const keys = route.split(' ');
      if (keys.length !== Array.from(params).length || !keys.every(key => params.has(key) && validStaffPart(key, params.get(key)))) continue;
      const clean = new URL(url.href);
      clean.pathname += '/' + keys.map(key => params.get(key)).join('/');
      clean.search = '';
      return clean;
    }
    return url;
  }

  function replaceStaffAddress(url) {
    history.replaceState(history.state, '', cleanStaffAddress(url));
    shownPath = location.pathname + location.search;
  }

  function startStaffRoutes() {
    const current = new URL(location.href);
    if (current !== cleanStaffAddress(current)) replaceStaffAddress(current);
    // Keep copied links and links opened in a new tab consistent with normal clicks.
    const selector = 'a[href*="?"]';
    const tidy = link => {
      const path = link.getAttribute('href');
      if (!path.startsWith(apiPrefix + '/')) return;
      const url = new URL(link.href);
      const clean = cleanStaffAddress(url);
      if (url !== clean) link.setAttribute('href', clean.pathname + clean.hash);
    };
    const main = $('#main');
    if (!main) return;
    main.querySelectorAll(selector).forEach(tidy);
    new MutationObserver(records => {
      for (const record of records) for (const added of record.addedNodes) {
        if (added.nodeType !== 1) continue;
        if (added.matches(selector)) tidy(added);
        added.querySelectorAll(selector).forEach(tidy);
      }
    }).observe(main, { childList: true, subtree: true });
  }
