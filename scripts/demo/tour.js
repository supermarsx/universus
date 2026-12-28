// Fictional state lasts until reload. No API, cookies, browser storage or login.
(() => {
  const all = selector => [...document.querySelectorAll(selector)];
  const views = all('[data-view]');
  const status = document.querySelector('[data-feedback]');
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
  document.querySelector('[data-reset]')?.addEventListener('click', () => location.reload());
  document.querySelector('[data-refresh]')?.addEventListener('click', () => location.reload());
  document.querySelector('[data-search]')?.addEventListener('input', event => {
    const query = event.target.value.trim().toLowerCase();
    const rows = all('[data-view="players"] tbody tr');
    for (const row of rows) row.hidden = !row.cells[0].textContent.toLowerCase().includes(query);
    status.textContent = 'Fictional players · ' + rows.filter(row => !row.hidden).length + ' matches';
  });
})();
