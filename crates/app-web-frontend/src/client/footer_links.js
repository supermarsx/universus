  // Read the operator's current links when the menu is first opened.
  $('.footer-legal')?.addEventListener('toggle', async ({ currentTarget: menu }) => {
    const box = $('[data-footer-links]', menu);
    if (!box || !menu.open || box.dataset.loaded) return;
    box.dataset.loaded = 'pending';
    try {
      const legal = await api('/api/auth/legal');
      const add = (label, href) => {
        if (!label || !href?.startsWith('https://')) return;
        const link = document.createElement('a');
        link.textContent = label;
        link.href = href;
        link.target = '_blank';
        link.rel = 'noopener noreferrer';
        box.append(link);
      };
      add(legal.complaintsLabel || box.dataset.complaints, legal.complaintsUrl);
      for (const line of (legal.footerLinks || '').split('\n')) {
        const [label, href] = line.split('|');
        add(label.trim(), href?.trim());
      }
      box.dataset.loaded = 'yes';
    } catch { delete box.dataset.loaded; }
  });
