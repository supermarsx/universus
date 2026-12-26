  // Use the parsed origin, never the label or an untrusted URL substring.
  async function visitDestination(address, newTab = false) {
    let url;
    try { url = new URL(address, location.href); } catch { return false; }
    const web = ['https:', 'http:'].includes(url.protocol);
    if (url.username || url.password || (!web && !['mailto:', 'tel:'].includes(url.protocol))) return false;
    if (url.origin !== location.origin) {
      const host = web ? url.origin : url.protocol + url.pathname;
      const sure = await confirmAction({
        title: t('shell.leave_game'), text: t('shell.outside', { host }), confirm: t('shell.visit')
      });
      if (!sure) return false;
    }
    if (web && newTab) window.open(url.href, '_blank', 'noopener,noreferrer');
    else window.location.assign(url.href);
    return true;
  }

  function guardDestination(event) {
    const link = event.target.closest?.('a[href]');
    if (!link || event.defaultPrevented || event.button > 1) return;
    let url;
    try { url = new URL(link.getAttribute('href'), document.baseURI); }
    catch { event.preventDefault(); return; }
    if (url.origin === location.origin && !url.username && !url.password) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    visitDestination(url.href, link.target === '_blank' || event.button === 1 || event.ctrlKey || event.metaKey || event.shiftKey);
  }
  document.addEventListener('click', guardDestination, true);
  document.addEventListener('auxclick', guardDestination, true);
