// Fictional state lasts until reload. No API, cookies, browser storage or login.
(() => {
  const all = selector => [...document.querySelectorAll(selector)];
  const views = all('[data-view]');
  const status = document.querySelector('[role=status]');
  const reduced = window.matchMedia('(prefers-reduced-motion: reduce)');
  const motion = () => { document.documentElement.dataset.motion = reduced.matches ? 'reduced' : 'full'; };
  reduced.addEventListener('change', motion);
  motion();
  function show() {
    if (location.hash === '#main') return;
    const active = views.find(view => '#' + view.dataset.view === location.hash) || views[0];
    views.forEach(view => { view.hidden = view !== active; });
    for (const link of all('[data-page]')) {
      const current = link.dataset.page === active.dataset.view;
      link.classList.toggle('active', current);
      if (current) link.setAttribute('aria-current', 'page');
      else link.removeAttribute('aria-current');
    }
    scrollTo(0,0);
  }
  window.addEventListener('hashchange', show);
  show();
  const stocks = all('[data-stock]').slice(0,3);
  const balance = stocks.map(node => Number(node.dataset.start));
  const buttons = all('[data-price]');
  const cost = button => button.dataset.price.split(',').map(Number);
  for (const button of buttons) {
    button.addEventListener('click', () => {
      if (button.disabled) return;
      const price = cost(button);
      const card = button.closest('[data-card]');
      const unit = button.dataset.action === 'Build';
      const level = Number(card.dataset.level) + 1;
      stocks.forEach((node,i) => {
        balance[i] -= price[i];
        node.textContent = balance[i].toLocaleString('en-US');
      });
      card.dataset.level = level;
      card.querySelector('.level-chip').textContent = unit ? level + ' here' : 'Level ' + level;
      status.textContent = 'Practice · ' + card.querySelector('h3').textContent + ' completed';
      if (!unit) {
        const next = price.map(amount => Math.ceil(amount * (button.dataset.action === 'Upgrade' ? 1.5 : 2)));
        button.dataset.price = next.join(',');
        button.lastChild.textContent = button.dataset.action + ' to ' + (level+1);
        stocks.forEach((node,i) => {
          if (price[i]) card.querySelector('.cost .resource-' + node.dataset.stock).lastChild.textContent = next[i].toLocaleString('en-US');
        });
      }
      for (const item of buttons) {
        if (cost(item).some((amount,i) => amount > balance[i])) {
          item.disabled = true;
          item.textContent = 'Insufficient resources';
        }
      }
    });
  }
  document.querySelector('[data-reset]')?.addEventListener('click', () => location.reload());
  document.querySelector('[data-refresh]')?.addEventListener('click', () => location.reload());
  document.querySelector('[data-search]')?.addEventListener('input', event => {
    const query = event.target.value.trim().toLowerCase();
    const rows = all('[data-view="players"] tbody tr');
    for (const row of rows) row.hidden = !row.cells[0].textContent.toLowerCase().includes(query);
    status.textContent = 'Fictional players · ' + rows.filter(row => !row.hidden).length + ' matches';
  });
})();
