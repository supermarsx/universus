
  // Publisher copy is data. Keep it outside the refreshable view and never
  // replace the sign-in form, navigation, or a player's unfinished order.
  const siteContent = (() => {
    const positions = ['banner', 'top', 'bottom', 'sidebar'];
    const hosts = new Map();
    const active = new Map();
    let page = '', universe = 0, items = [], timer, narrow;
    const time = (stamp, fallback) => stamp ? Date.parse(stamp) : fallback;
    const text = value => typeof value === 'string' ? value.trim() : '';

    function internal(path) {
      if (!/^\/(?!\/)[a-zA-Z0-9_/?&=.#-]{0,255}$/.test(path)) return false;
      try {
        const url = new URL(path, window.location.origin);
        return url.origin === window.location.origin && !url.pathname.startsWith('//');
      } catch { return false; }
    }

    function picture(path) {
      return internal(path) && /^\/[\w./-]+\.(?:png|webp|gif|jpe?g)$/i.test(path);
    }

    function block(item) {
      const node = document.createElement('article');
      node.className = 'site-block';
      const source = text(item.image);
      if (picture(source)) {
        const image = document.createElement('img');
        image.alt = text(item.alt);
        image.loading = 'lazy';
        image.decoding = 'async';
        image.src = source;
        node.append(image);
      }
      const copy = document.createElement('div');
      for (const [tag, value] of [['h2', item.title], ['p', item.text]]) {
        if (!text(value)) continue;
        const line = document.createElement(tag);
        line.dir = 'auto';
        line.textContent = text(value);
        copy.append(line);
      }
      if (text(item.action) && internal(text(item.link))) {
        const link = document.createElement('a');
        link.className = 'button secondary compact-button';
        link.textContent = text(item.action);
        link.href = text(item.link);
        copy.append(link);
      }
      if (copy.childElementCount) node.append(copy);
      return node;
    }

    function slot(position) {
      if (hosts.has(position)) return hosts.get(position);
      const host = document.createElement('div');
      host.className = 'site-blocks site-' + position;
      hosts.set(position, host);
      const content = $('#content');
      const main = $('#main');
      if (main) {
        if (position === 'banner') ($('.page-head', main) || content).before(host);
        if (position === 'top') content.before(host);
        if (position === 'bottom') content.after(host);
      } else {
        if (position === 'banner') content.prepend(host);
        if (position === 'top') $('h1', content).after(host);
        if (position === 'bottom') content.append(host);
      }
      if (position === 'sidebar' || (!main && position === 'bottom')) placeSidebar();
      return host;
    }

    function placeSidebar() {
      const sidebar = hosts.get('sidebar');
      if (!sidebar) return;
      const rail = !narrow.matches && $('.rail-links');
      if (rail) rail.append(sidebar);
      else if ($('#main')) (hosts.get('bottom') || $('#content')).after(sidebar);
      else $('#content').append(sidebar);
    }

    function refresh() {
      window.clearTimeout(timer);
      const now = serverNow();
      let next = Infinity;
      for (const item of items) {
        const scoped = (item.page === '*' || item.page === page) &&
          (item.universe === 0 || item.universe === universe);
        const shown = scoped && item.from <= now && now < item.until;
        if (scoped && now < item.until) next = Math.min(next, now < item.from ? item.from : item.until);
        const node = active.get(item);
        if (node && !shown) {
          node.remove();
          active.delete(item);
        } else if (shown && !node) {
          const article = block(item);
          if (!article.childElementCount) continue;
          const host = slot(item.position);
          // Keep the published order even when an earlier item starts later.
          const following = items.find(other => other.index > item.index && other.position === item.position && active.has(other));
          host.insertBefore(article, active.get(following) || null);
          active.set(item, article);
        }
      }
      if (Number.isFinite(next)) timer = window.setTimeout(refresh, Math.min(2147483647, Math.ceil(next - now) + 1));
    }

    function start() {
      const template = $('#site-content');
      if (!template || meta('staff-view') || !$('#content')) return;
      const game = !!$('#main');
      page = game ? $('#content [data-view]')?.dataset.view : $('#login-form') ? 'login' : $('#register-form') ? 'register' : '';
      if (!page) return;
      let rows;
      try { rows = JSON.parse(template.content.textContent); } catch { return; }
      if (!Array.isArray(rows)) return;
      items = rows.filter(row => row?.enabled === true && positions.includes(row.position)
          && (!row.locale || row.locale === language) && Number.isSafeInteger(row.universe) && row.universe >= 0)
        .map((row, index) => ({ ...row, index, from: time(row.start, -Infinity), until: time(row.end, Infinity) }))
        .filter(row => row.from < row.until);
      if (!items.length) return;
      narrow = window.matchMedia('(max-width: 78rem)');
      narrow.addEventListener('change', placeSidebar);
      document.addEventListener('universus:clock', refresh);
      document.addEventListener('visibilitychange', refresh);
      window.addEventListener('pageshow', refresh);
      refresh();
    }
    function visit(view) {
      if (!items.length || page === view) return;
      page = view;
      refresh();
    }
    function scope(id) {
      if (!items.length || !Number.isSafeInteger(id) || id <= 0) return;
      universe = id;
      refresh();
    }
    return { start, visit, scope };
  })();
