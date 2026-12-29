
  // The actual page remains the server's canonical route for prefetch, ads,
  // navigation and the view registry. Only history uses the short address.
  const playerPaths = (() => {
    const rules = playerPathRules.map(([page, pattern]) => {
      const [prefix, ...params] = pattern.split('/:');
      const fields = params.map(param => {
        const [name, choices] = param.split('=');
        const accepts = !choices ? value => /^[1-9][0-9]{0,18}$/.test(value)
          : choices === 'key' ? value => /^[a-z][a-z0-9_]{0,63}$/.test(value)
            : value => choices.split('|').includes(value);
        return { name, accepts };
      });
      return { page, prefix, fields };
    });

    function expand(address = window.location.href) {
      const url = new URL(address, window.location.href);
      if (url.origin !== window.location.origin || window.practiceLocation) return url;
      for (const { page, prefix, fields } of rules) {
        if (!url.pathname.startsWith(prefix + '/')) continue;
        const values = url.pathname.slice(prefix.length + 1).split('/');
        if (values.length !== fields.length || !fields.every((field, i) => field.accepts(values[i]))) continue;
        url.pathname = page;
        if (page === '/galaxy' && values.length === 3) url.searchParams.set('at', values.join(':'));
        else fields.forEach(({ name }, i) => url.searchParams.set(name, values[i]));
        break;
      }
      return url;
    }

    function clean(address) {
      const url = expand(address);
      if (url.origin !== window.location.origin || window.practiceLocation || !url.search) return address;
      if (!rules.some(rule => rule.page === url.pathname)) return address;
      const params = url.searchParams;
      if (url.pathname === '/leaderboard') {
        if (params.has('page') && !params.has('category')) params.set('category', 'total');
        if (params.has('category') && !params.has('board')) params.set('board', 'players');
      }
      const at = url.pathname === '/galaxy' && params.get('at');
      if (at && /^[1-9]\d{0,18}(:[1-9]\d{0,18}){2}$/.test(at)) {
        url.pathname += '/' + at.replaceAll(':', '/');
        params.delete('at');
      } else {
        for (const { page, prefix, fields } of rules) {
          if (page !== url.pathname) continue;
          const values = fields.map(({ name }) => params.get(name) || '');
          if (!fields.every((field, i) => field.accepts(values[i]))) continue;
          url.pathname = prefix + '/' + values.join('/');
          fields.forEach(({ name }) => params.delete(name));
          break;
        }
      }
      return url.pathname + url.search + url.hash;
    }
    function select(name, value, clear = []) {
      const url = expand();
      clear.forEach(key => url.searchParams.delete(key));
      url.searchParams.set(name, value);
      window.history.replaceState(window.history.state, '', clean(url));
    }
    return { expand, clean, select };
  })();
