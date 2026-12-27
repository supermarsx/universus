  // The receiving login leaves a ten-minute HttpOnly proof in this browser.
  // Never put it in script, an invitation code or a player-visible URL.
  function showPrizeTransfer(root) {
    const area = $('[data-season-transfer]', root);
    if (!area || meta('staff-view')) return;
    area.innerHTML = `<details class="panel"><summary>${escapeHtml(t('prizes.optional'))}</summary><div data-prizes></div></details>`;
    const details = $('details', area);
    const content = $('[data-prizes]', details);
    const load = async () => {
      loading(content, t('gameplay.loading'));
      try {
        const { enabled, destination, prizes } = await api('/api/achievements/prizes', { cache: 'no-store', fresh: true });
        if (!enabled) {
          area.innerHTML = `<p class="field-hint">${escapeHtml(t('prizes.local'))}</p>`;
          return;
        }
        const items = prizes.map(p => [String(p.seasonId), [p.season, p.darkMatter && darkMatterText(p.darkMatter),
          p.cosmetic && cosmeticName({ code: p.cosmetic })].filter(Boolean).join(' · ')]);
        const target = destination && `${destination.name} · ${destination.universe}`;
        const ready = destination && items.length;
        content.innerHTML = `<p class="field-hint">${escapeHtml(t('prizes.how'))}</p>
          ${destination ? `<p><strong>${escapeHtml(t('prizes.destination', { name: target }))}</strong></p>` : ''}
          ${ready ? `<form class="stacked-form narrow-form" method="post" data-send>
            ${choiceHtml({ fieldId: 'season-prize', name: 'season', label: t('prizes.prize'), value: items[0][0], options: items })}
            <button type="submit">${escapeHtml(t('prizes.move'))}</button></form>` :
          `${items.length ? `<ul>${items.map(([,label]) => `<li>${escapeHtml(label)}</li>`).join('')}</ul>` : `<p>${escapeHtml(t('prizes.none'))}</p>`}
          <form class="stacked-form narrow-form" method="post">
            <div class="field"><label for="prize-winner">${escapeHtml(t('prizes.winner'))}</label>
            <input id="prize-winner" name="winner" required maxlength="50" autocomplete="off"></div>
            <button type="submit">${escapeHtml(t('prizes.prepare'))}</button></form>`}
          <p class="form-feedback" role="status"></p>`;
        finish(content);
        const form = $('form', content);
        form.addEventListener('submit', event => {
          event.preventDefault();
          const button = $('button[type="submit"]', form);
          const note = $('.form-feedback', content);
          withButtonLock(button, async () => {
            note.textContent = '';
            try {
              let result;
              if (ready) {
                const [id, label] = items.find(([id]) => id === form.elements.season.value);
                if (!await confirmAction({ title: t('prizes.title'), text: t('prizes.confirm', { prize: label, name: target }),
                  confirm: t('prizes.move'), danger: true })) return;
                result = await withIdentity(() => send('/api/achievements/prizes/transfer', { seasonId: Number(id), destinationId: destination.id }), '/achievements?tab=seasons');
              } else {
                const winnerName = form.elements.winner.value.trim();
                result = await withIdentity(() => send('/api/achievements/prizes/prepare', { winnerName }), '/achievements?tab=seasons');
              }
              if (!result) return;
              form.remove();
              note.classList.remove('is-error');
              note.textContent = ready ? t('prizes.done') : t('prizes.prepared');
              if (ready) shell.refresh();
            } catch (error) {
              note.classList.add('is-error');
              note.textContent = ({ prize_invalid: t('prizes.invalid'), prize_balance: t('prizes.balance'),
                prize_cosmetic: t('prizes.cosmetic') })[error.code] || error.message;
            }
          });
        });
      } catch (error) { failure(content, error, load); }
    };
    details.addEventListener('toggle', () => { if (details.open) load(); });
  }
