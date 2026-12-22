  async function loadAccount(root) {
    const reload = () => loadAccount(root);
    loading(root, 'Loading account profile…');
    try {
      const profile = await api('/api/account/profile');
      root.innerHTML = `<section class="dashboard-grid"><article class="panel"><span class="eyebrow">Identity</span><h2>${escapeHtml(profile.username)}</h2><dl class="detail-list"><div><dt>Account ID</dt><dd>${escapeHtml(profile.id)}</dd></div><div><dt>Email</dt><dd>${escapeHtml(profile.email)}</dd></div><div><dt>Alliance</dt><dd>${escapeHtml(profile.allianceTag || 'Unaligned')}</dd></div><div><dt>Rank</dt><dd>${profile.rank ? `#${formatNumber(profile.rank)}` : 'Not ranked'}</dd></div></dl></article><article class="panel"><span class="eyebrow">Account controls</span><h2>Security and privacy</h2><div class="action-list"><a href="/account/security">Review session security <span>→</span></a><a href="/account/2fa">Configure two-factor authentication <span>→</span></a><a href="/account/privacy">Privacy and data controls <span>→</span></a><a href="/account/transfer">Account transfer <span>→</span></a></div><p class="contract-note">Profile editing is read-only until the gateway publishes an account update contract.</p></article></section>`;
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

