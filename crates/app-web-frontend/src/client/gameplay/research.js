  async function loadResearch(root) {
    const reload = () => loadResearch(root);
    clearLiveTimers(root);
    loading(root, 'Resolving research network…');
    try {
      const [levels, queue] = await Promise.all([api('/api/research'), api('/api/research/queue')]);
      const quotes = await Promise.all(levels.map((tech) => captureApi(
        `/api/research/${encodeURIComponent(tech.techId)}/cost`, { method: 'POST' }
      )));
      const technologies = levels.map((tech, index) => ({ ...tech, quote: quotes[index] }));
      root.innerHTML = `<div class="progression-toolbar"><p class="contract-note"><strong>Account-global research:</strong> the gateway authoritatively selects your highest-level research lab for both quote and enqueue.</p><button type="button" class="secondary" id="research-refresh">Refresh queue and quotes</button></div><section class="progression-layout"><article class="panel progression-catalog"><div class="panel-heading"><div><span class="eyebrow">Technology matrix</span><h2>All research disciplines</h2></div><span class="count-badge">${technologies.length}</span></div><div class="card-grid" id="research-cards">${technologies.map((tech) => `<article class="tech-card ${tech.quote.ok ? '' : 'is-locked'}"><div class="panel-heading"><h3>${escapeHtml(tech.name)}</h3><span class="level-chip">Lv ${formatNumber(tech.level)} → ${formatNumber(numeric(tech.level) + 1)}</span></div>${tech.quote.ok ? `<p class="quote-context">Research lab planet ${escapeHtml(tech.quote.value.planetId)}</p>${costMarkup(tech.quote.value)}` : `<p class="unavailable-reason" role="note">${escapeHtml(tech.quote.error)}</p>`}<button type="button" class="research-start" data-tech="${escapeHtml(tech.techId)}" ${tech.quote.ok && !queue.length ? '' : 'disabled'}>${queue.length ? 'Research queue occupied' : tech.quote.ok ? 'Research next level' : 'Prerequisites unmet'}</button><div class="inline-result" role="status" aria-live="polite"></div></article>`).join('')}</div></article><aside class="progression-sidebar"><section class="panel"><div class="panel-heading"><div><span class="eyebrow">Active queue</span><h2>Research in progress</h2></div><button type="button" class="secondary compact-button" id="research-queue-refresh">Refresh</button></div>${queue.length ? queue.map((item) => `<div class="queue-item"><strong>${escapeHtml(pretty(item.techId))} → level ${formatNumber(item.levelTarget)}</strong><span>Lab planet ${escapeHtml(item.planetId)} · ${queueCountdown(item.finishesInSeconds)}</span></div>`).join('') : '<div class="empty-state compact">The research queue is idle.</div>'}</section></aside></section>`;
      $('#research-refresh', root)?.addEventListener('click', reload);
      $('#research-queue-refresh', root)?.addEventListener('click', reload);
      $$('.research-start:not(:disabled)', root).forEach((button) => button.addEventListener('click', () => {
        const result = $('.inline-result', button.closest('.tech-card'));
        withButtonLock(button, async () => {
          result.textContent = 'Revalidating authoritative research quote…';
          const quote = await captureApi(`/api/research/${encodeURIComponent(button.dataset.tech)}/cost`, { method: 'POST' });
          if (!quote.ok) {
            result.textContent = quote.error;
            result.classList.add('is-error');
            return;
          }
          try {
            const queued = await api('/api/research/start', { method: 'POST', body: jsonBody({ technologyType: button.dataset.tech }) });
            result.textContent = `Level ${queued.levelTarget} queued at lab ${queued.planetId} · ${formatDuration(queued.finishesInSeconds)}.`;
            await reload();
          } catch (error) {
            result.textContent = error.message;
            result.classList.add('is-error');
          }
        });
      }));
      wireCountdowns(root);
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

