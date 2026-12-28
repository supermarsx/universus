  // --- The reading site -------------------------------------------------------

  if (!guide) return;
  const said = guide.querySelector('[data-guide-said]');
  const wide = window.matchMedia('(min-width: 60rem)');
  const labels = guide.dataset;

  function made(name, attributes = {}, text = '') {
    const node = document.createElement(name);
    for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
    node.textContent = text;
    return node;
  }

  // --- The drawer: the sidebar moves into a dialog, which keeps the focus ------

  const side = guide.querySelector('.guide-side');
  const menu = guide.querySelector('[data-guide-menu]');
  const drawer = made('dialog', { class: 'guide-drawer', 'aria-label': side.getAttribute('aria-label') });
  const closer = guide.querySelector('[data-guide-close]').cloneNode(true);
  const home = document.createComment('sidebar');
  side.before(home);
  drawer.append(closer);
  guide.append(drawer);
  closer.addEventListener('click', () => drawer.close());
  menu.setAttribute('role', 'button');
  menu.setAttribute('aria-haspopup', 'dialog');
  menu.addEventListener('click', (event) => {
    event.preventDefault();
    drawer.append(side);
    drawer.showModal();
    side.querySelector('[aria-current]')?.scrollIntoView({ block: 'center' });
  });
  drawer.addEventListener('close', () => { home.after(side); if (!wide.matches) menu.focus(); });
  drawer.addEventListener('click', (event) => { if (event.target === drawer || event.target.closest('a')) drawer.close(); });
  wide.addEventListener('change', () => { if (wide.matches && drawer.open) drawer.close(); }, { signal });
  if (wide.matches) {
    const here = side.querySelector('[aria-current]');
    if (here) side.scrollTop = here.offsetTop - side.clientHeight / 2;
  }

  // --- Which section is being read ----------------------------------------------

  const list = [...guide.querySelectorAll('.guide-here a')];
  const heads = list.map((link) => guide.querySelector('#' + CSS.escape(decodeURIComponent(link.hash.slice(1)))));
  function mark() {
    const line = reader ? reader.getBoundingClientRect().top + reader.clientHeight / 3 : window.innerHeight / 3;
    let at = heads.findLastIndex((head) => head && head.getBoundingClientRect().top < line);
    if (reader ? reader.clientHeight + reader.scrollTop >= reader.scrollHeight - 2
        : window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 2) at = heads.length - 1;
    list.forEach((link, index) => {
      if (index === Math.max(at, 0)) link.setAttribute('aria-current', 'location');
      else link.removeAttribute('aria-current');
    });
  }
  if (list.length) {
    let waiting = false;
    (reader || window).addEventListener('scroll', () => {
      if (waiting) return;
      waiting = true;
      requestAnimationFrame(() => { waiting = false; mark(); });
    }, { passive: true, signal });
    mark();
  }

  // --- Copying --------------------------------------------------------------------

  async function copy(text, button) {
    try { await navigator.clipboard.writeText(text); }
    catch { said.textContent = labels.failed; return; }
    said.textContent = labels.copied;
    button.classList.add('is-copied');
    setTimeout(() => { button.classList.remove('is-copied'); said.textContent = ''; }, 2000);
  }
  if (navigator.clipboard) {
    for (const head of guide.querySelectorAll('.guide-text :is(h2, h3)[id]')) {
      const box = made('div', { class: 'guide-heading' });
      const button = made('button', { type: 'button', class: 'guide-copy', 'aria-label': `${labels.copyLink}: ${head.textContent}`, title: labels.copyLink }, '#');
      button.addEventListener('click', () => copy(`${(labels.address || window.location.href).split('#')[0]}#${head.id}`, button));
      head.before(box);
      box.append(head, button);
    }
    for (const box of guide.querySelectorAll('.guide-code')) {
      const button = made('button', { type: 'button', class: 'secondary compact-button guide-copy-code' }, labels.copyCode);
      button.addEventListener('click', () => copy(box.querySelector('code').textContent, button));
      box.append(button);
    }
  }

  // --- Search while typing ----------------------------------------------------------

  const dialog = guide.querySelector('[data-guide-search]');
  const input = dialog.querySelector('input');
  const count = dialog.querySelector('.guide-count');
  const results = dialog.querySelector('.guide-results');
  const find = guide.querySelector('[data-guide-find]');
  let search = null;
  let loading = null;
  let chosen = -1;

  /** The index comes when somebody searches for the first time. */
  function load() {
    if (reader && window.guideIndex?.length) {
      search = searchIn(window.guideIndex.flatMap(book => book.rows));
      return Promise.resolve();
    }
    loading ||= Promise.all(labels.indexes.split(' ').filter(Boolean).map((address) => new Promise((resolve, reject) => {
      const script = made('script', { src: address });
      script.addEventListener('load', resolve);
      script.addEventListener('error', () => { script.remove(); reject(new Error(address)); });
      document.head.append(script);
    }))).then(() => {
      search = searchIn((window.guideIndex || []).flatMap((book) => book.rows));
    }, () => { loading = null; window.guideIndex = []; });
    return loading;
  }

  function choose(at) {
    const options = [...results.children];
    options[chosen]?.setAttribute('aria-selected', 'false');
    chosen = options.length ? (at + options.length) % options.length : -1;
    const option = options[chosen];
    if (!option) return input.removeAttribute('aria-activedescendant');
    option.setAttribute('aria-selected', 'true');
    option.scrollIntoView({ block: 'nearest' });
    input.setAttribute('aria-activedescendant', option.id);
  }

  /** Everything becomes text, never HTML: words of the reader stand in it. */
  function textWith(name, className, text, words) {
    const node = made(name, { class: className });
    for (const [piece, found] of marked(text, words)) node.append(found ? made('mark', {}, piece) : piece);
    return node;
  }

  function show() {
    const asked = input.value.trim();
    chosen = -1;
    input.removeAttribute('aria-activedescendant');
    results.replaceChildren();
    input.setAttribute('aria-expanded', 'false');
    if (!asked) { count.textContent = ''; return; }
    if (!search) { count.textContent = loading ? labels.loading : labels.failed; return; }
    const found = search(asked);
    const hits = found.length ? found : search.nearest(asked);
    hits.forEach((hit, index) => {
      const link = made('a', { class: 'guide-hit', id: `guide-hit-${index}`, role: 'option', 'aria-selected': 'false', tabindex: '-1', href: labels.root + hit.address });
      if (hit.heading) link.append(textWith('strong', '', hit.heading, hit.words), textWith('small', '', hit.title, []));
      else link.append(textWith('strong', '', hit.title, hit.words));
      link.append(textWith('span', 'guide-excerpt', hit.excerpt, hit.words));
      results.append(link);
    });
    input.setAttribute('aria-expanded', String(hits.length > 0));
    count.textContent = found.length ? labels.results.replace('{count}', String(found.length)) : labels.nothing;
    if (hits.length) choose(0);
  }

  function open() {
    if (dialog.open) return;
    if (drawer.open) drawer.close();
    dialog.showModal();
    input.select();
    if (!search) { load().then(show); show(); }
  }

  find.setAttribute('role', 'button');
  find.setAttribute('aria-haspopup', 'dialog');
  find.setAttribute('aria-keyshortcuts', '/ Control+K');
  find.addEventListener('click', (event) => { event.preventDefault(); open(); });
  // A link that acts as a button also answers the space bar.
  for (const link of [find, menu]) link.addEventListener('keydown', (event) => { if (event.key === ' ') { event.preventDefault(); link.click(); } });
  dialog.querySelector('[data-guide-close]').addEventListener('click', () => dialog.close());
  dialog.addEventListener('close', () => find.focus({ preventScroll: true }));
  dialog.addEventListener('click', (event) => { if (event.target === dialog || event.target.closest('a')) dialog.close(); });
  input.addEventListener('input', show);
  input.addEventListener('keydown', (event) => {
    const steps = { ArrowDown: 1, ArrowUp: -1 };
    if (event.key in steps) { event.preventDefault(); choose(chosen + steps[event.key]); }
    if (event.key === 'Enter') { event.preventDefault(); results.children[chosen]?.click(); }
    // Browsers only empty the field with it.
    if (event.key === 'Escape') { event.preventDefault(); dialog.close(); }
  });
  (reader?.closest('dialog') || document).addEventListener('keydown', (event) => {
    if (event.isComposing || event.altKey) return;
    const writing = event.target.closest?.('input, textarea, select, [contenteditable]');
    const command = (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k';
    if (!command && (event.key !== '/' || event.ctrlKey || event.metaKey || writing)) return;
    if (!command && (reader || document).querySelector('dialog[open]')) return;
    event.preventDefault();
    open();
  }, { signal });
