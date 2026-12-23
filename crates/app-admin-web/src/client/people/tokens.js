  // --- The access of a player's assistants --------------------------------------------

  /**
   * Which assistants can act for the player, and an end to all of it. The API
   * keeps no token that could be shown.
   */
  async function showTokens(target, row) {
    if (!target) return;
    // The shard of the player, as the address of the page names it.
    const headers = shardOf({ shardId: query().get('shard') });
    async function load() {
      loading(target, t('watch.tokens.title'));
      let tokens;
      try { ({ tokens } = await staffApi(`/api/admin/mcp/users/${Number(row.id)}/tokens`, { headers })); }
      catch (error) { return failure(target, error, load); }
      const usable = tokens.filter((token) => token.usable);
      target.innerHTML = `<p class="field-hint">${say('watch.tokens.text')}</p>${dataTable({ caption: t('watch.tokens.title'), rows: usable, empty: t('watch.tokens.none'), columns: [
        { label: t('configuration.name'), html: (token) => written(token.name) },
        { label: t('configuration.mcp.scopes'), html: (token) => `<span class="long-text">${escapeHtml(token.scopes.join(', '))}</span>` },
        { label: t('watch.tokens.created'), html: (token) => time(token.createdAtUnix) },
        { label: t('configuration.mcp.last_used'), html: (token) => token.lastUsedAtUnix ? time(token.lastUsedAtUnix) : say('configuration.mcp.never') }
      ] })}${usable.length && row.id !== ownId ? `<div class="button-row">${button('revoke-tokens', t('watch.tokens.revoke'), { tone: 'danger' })}</div>` : ''}`;
      wireActions(target, {
        'revoke-tokens': async () => {
          const answer = await act({
            title: t('watch.tokens.revoke'), target: player(row.id, row.username), effect: t('watch.tokens.effect', { count: usable.length }), confirm: t('watch.tokens.revoke'),
            send: ({ reason }) => staffApi(`/api/admin/mcp/users/${Number(row.id)}/tokens/revoke`, { method: 'POST', headers, body: jsonBody({ reason }) })
          });
          if (!answer) return;
          done(t('watch.tokens.revoked', { count: answer.revoked }));
          await load();
        }
      });
      finish(target);
    }
    await load();
  }

