
  // The text never supplies an href, a link label or markup. Keep unresolved
  // references literal, including deleted or out-of-universe identities.
  function communityText(text) {
    const seen = new Set();
    const body = escapeHtml(String(text ?? '').replace(/\r\n?/g, '\n'))
      .replace(/(?<!\[)\[\[(player|alliance):([1-9][0-9]{0,9})\]\](?!\])/g, (raw, kind, key) => {
        if (Number(key) > 2147483647 || (!seen.has(raw) && seen.size >= 8)) return raw;
        seen.add(raw);
        return `<span data-community-ref="${kind}:${key}">${raw}</span>`;
      });
    // The span also preserves the first newline that HTML strips after <pre>.
    return `<pre class="community-text" tabindex="0" dir="ltr"><span>${body}</span></pre>`;
  }

  async function wireCommunityText(root) {
    const targets = new Map();
    for (const node of root.querySelectorAll('.community-text [data-community-ref]')) {
      const key = node.dataset.communityRef;
      if (!targets.has(key)) targets.set(key, []);
      targets.get(key).push(node);
    }
    await Promise.all([...targets].map(async ([token, nodes]) => {
      const match = /^(player|alliance):([1-9][0-9]{0,9})$/.exec(token);
      if (!match || Number(match[2]) > 2147483647) return;
      const [, kind, key] = match;
      const player = kind === 'player';
      const answer = await captureApi(player ? `/api/users/${key}/profile` : `/api/alliances/${key}`);
      if (!answer.ok || String(answer.value?.id) !== key) return;
      const name = player ? answer.value.username : answer.value.tag;
      if (typeof name !== 'string' || !name.trim()) return;
      for (const node of nodes) {
        if (!root.contains(node)) continue;
        const link = document.createElement('a');
        link.href = player ? `/players?id=${key}` : `/alliance?id=${key}`;
        link.dir = 'auto';
        link.textContent = player ? '@' + name : '[' + name + ']';
        node.replaceWith(link);
      }
    }));
  }
