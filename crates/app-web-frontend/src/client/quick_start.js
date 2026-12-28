  // Coach marks point at the controls of this shell. No fake orders, view
  // changes or writes to browser storage. Only leaving the tour marks it seen.
  const quickStart = (() => {
    let offered = false, didSee = false, active;
    const steps = [
      ['shell.tour.welcome', 'shell.tour.title', '.colony-button'],
      ['shell.tour.stocks', 'shell.tour.stocks_title', '#resource-bar'],
      ['shell.tour.energy', 'shell.resource.energy', '[data-resource="energy"]'],
      ...['shell.tour.buildings', 'shell.tour.research', 'shell.tour.shipyard',
          'shell.tour.galaxy', 'shell.tour.fleet'].map(copy => {
        const key = copy.split('.').pop();
        return [copy, 'page.' + key, '.nav-link[href="/' + key + '"]', '/' + key];
      }),
      ['shell.tour.ready', 'shell.tour.ready_title', '[aria-controls="account-menu"]', '/buildings']
    ];
    function configure(options) {
      if (meta('staff-view') || options?.enabled !== true) return;
      offered = true;
      didSee = didSee || options.seen === true;
      const panel = $('[data-tour-settings]');
      if (panel) panel.hidden = false;
      if (!options.automatic || didSee || options.seen !== false || active) return;
      const attempt = () => {
        if (didSee || active || !sameSession() || $('.universe-shut, .is-restricted') ||
            document.activeElement?.matches('input, textarea, [contenteditable]')) return;
        const busy = $('dialog[open]');
        if (busy) busy.addEventListener('close', attempt, { once: true });
        else start();
      };
      requestAnimationFrame(attempt);
    }
    function settings(panel) {
      panel.hidden = !offered;
      $('button', panel).addEventListener('click', start);
    }
    function start() {
      if (!offered || active || !sameSession() || meta('staff-view')) return;
      let index = 0;
      const dialog = document.createElement('dialog');
      active = dialog;
      dialog.className = 'quick-start';
      dialog.setAttribute('aria-labelledby', 'tour-title');
      dialog.setAttribute('aria-describedby', 'tour-copy');
      dialog.innerHTML = `<div class="tour-focus" aria-hidden="true" hidden></div>
        <section class="tour-body">
          <div class="tour-top"><strong></strong><button type="button" class="quiet compact-button" data-skip>${escapeHtml(t('shell.tour.skip'))}</button></div>
          <progress aria-label="${escapeHtml(t('shell.tour.title'))}" max="${steps.length}"></progress>
          <h2 tabindex="-1" id="tour-title"></h2><p id="tour-copy"></p>
          <div class="tour-actions">
            <button type="button" class="secondary compact-button" data-back>${escapeHtml(t('shell.app.back'))}</button>
            <button type="button" class="secondary compact-button" data-explore></button>
            <button type="button" class="compact-button" data-next></button>
          </div>
        </section>`;
      const body = $('.tour-body', dialog), mark = $('.tour-focus', dialog);
      const back = $('[data-back]', dialog), next = $('[data-next]', dialog), explore = $('[data-explore]', dialog);
      const title = $('h2', dialog);
      // The same destinations move from the side rail to the bottom bar or
      // menu on small screens. Ignore copies in the unopened menu.
      function position() {
        const rect = $$(steps[index][2] + ', #menu-button')
          .map(node => node.getBoundingClientRect())
          .find(box => box.width && box.height && box.top >= 0 && box.bottom <= innerHeight && box.left >= 0 && box.right <= innerWidth);
        mark.hidden = true;
        body.style.removeProperty('left');
        body.style.removeProperty('top');
        if (!rect) return;
        const w = body.offsetWidth, h = body.offsetHeight;
        const left = Math.max(10, Math.min(innerWidth - w - 10, (rect.left + rect.right - w) / 2));
        const top = Math.max(10, Math.min(innerHeight - h - 10, (rect.top + rect.bottom - h) / 2));
        const place = [
          [rect.right + 18, top], [left, rect.bottom + 18],
          [left, rect.top - h - 18], [rect.left - w - 18, top]
        ].find(([x,y]) => x >= 10 && y >= 10 && x + w <= innerWidth - 10 && y + h <= innerHeight - 10);
        if (!place) return;
        Object.assign(mark.style, { left: rect.left - 3 + 'px', top: rect.top - 3 + 'px',
          width: rect.width + 6 + 'px', height: rect.height + 6 + 'px' });
        mark.hidden = false;
        body.style.left = place[0] + 'px';
        body.style.top = place[1] + 'px';
      }
      function draw() {
        const [key, label, , path] = steps[index];
        const last = index === steps.length - 1;
        $('strong', dialog).textContent = t('shell.tour.step', { step: index + 1, total: steps.length });
        $('progress', dialog).value = index + 1;
        title.textContent = t(label);
        $('#tour-copy', dialog).textContent = t(key);
        back.hidden = !index;
        explore.hidden = !path;
        if (path) explore.textContent = t('shell.tour.open', { page: last ? t('page.buildings') : t(label) });
        next.textContent = last ? t('shell.tour.finish') : t('shell.tour.next');
        body.scrollTop = 0;
        position();
        title.focus({ preventScroll: true });
      }
      async function markSeen() {
        if (didSee || !sameSession()) return;
        didSee = true;
        try { await send('/api/users/me/quick-start', {}); }
        catch {
          didSee = false;
          if (sameSession()) notify({ tone: 'warn', text: t('shell.tour.unsaved') });
        }
      }
      const observer = new ResizeObserver(position);
      dialog.addEventListener('close', () => {
        active = null;
        observer.disconnect();
        window.removeEventListener('resize', position);
        window.removeEventListener('popstate', depart);
        dialog.remove();
        if (dialog.returnValue === 'depart') return;
        const path = dialog.returnValue === 'explore' && steps[index][3];
        markSeen();
        if (path && sameSession()) openPage(path);
      }, { once: true });
      function depart() { dialog.close('depart'); }
      $('[data-skip]', dialog).addEventListener('click', () => dialog.close());
      explore.addEventListener('click', () => dialog.close('explore'));
      back.addEventListener('click', () => { if (index) { index--; draw(); } });
      next.addEventListener('click', () => {
        if (index === steps.length - 1) return dialog.close();
        index++;
        draw();
      });
      document.body.append(dialog);
      dialog.showModal();
      draw();
      observer.observe(body);
      window.addEventListener('resize', position);
      window.addEventListener('popstate', depart);
    }
    return { configure, settings, available: () => offered };
  })();
