  async function loadAlliance(root) {
    const reload = () => loadAlliance(root);
    loading(root, 'Opening alliance command net…');
    try {
      const [alliance, members, diplomacy] = await Promise.all([api('/api/alliance'), api('/api/alliance/members'), api('/api/alliance/diplomacy')]);
      root.innerHTML = `<section class="hero-panel alliance-hero"><span class="eyebrow">Alliance rank #${formatNumber(alliance.rank)}</span><h2>[${escapeHtml(alliance.tag)}] ${escapeHtml(alliance.name)}</h2><p>${formatNumber(alliance.memberCount)} active members</p></section><section class="dashboard-grid"><article class="panel"><div class="panel-heading"><h2>Roster</h2><span class="count-badge">${members.length}</span></div><table><thead><tr><th>Commander</th><th>Role</th><th class="number">Points</th></tr></thead><tbody>${members.map((member) => `<tr><td>${escapeHtml(member.username)}</td><td>${escapeHtml(pretty(member.role))}</td><td class="number">${formatNumber(member.points)}</td></tr>`).join('')}</tbody></table></article><article class="panel"><h2>Diplomatic relations</h2><div class="relation-list">${diplomacy.relations.map((relation) => { const relationClass = relation.relation === 'pact' ? 'ally' : relation.relation === 'war' ? 'war' : ''; return `<div class="relation-row"><strong>[${escapeHtml(relation.allyTag)}]</strong><span class="status-chip ${relationClass}">${escapeHtml(pretty(relation.relation))}</span></div>`; }).join('')}</div></article></section>`;
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

