
  // The text never supplies an href, a link label or markup. Keep unresolved
  // references literal, including deleted or out-of-universe identities.
  // Only matched pairs become elements. Input is already escaped and
  // contains only trusted reference placeholders. Never parse HTML attributes.
  function bioMarkup(body) {
    const tags = { b: 'strong', i: 'em', u: 'u', s: 's', h: 'span', center: 'span',
      quote: 'span', code: 'code', ul: 'span', ol: 'span', li: 'span' };
    const pieces = [], stack = [];
    let cursor = 0;
    for (const match of body.matchAll(/\[(\/?)(b|i|u|s|h|center|quote|code|ul|ol|li|hr)\]/g)) {
      const [raw, close, key] = match;
      pieces.push(body.slice(cursor, match.index));
      cursor = match.index + raw.length;
      const parent = stack.at(-1);
      if (parent?.key === 'code' && raw !== '[/code]') {
        pieces.push(raw);
      } else if (raw === '[hr]') {
        pieces.push('<span class="bio-hr" role="separator"></span>');
      } else if (close && parent?.key === key) {
        const { index } = stack.pop();
        pieces[index] = `<${tags[key]} class="bio-${key}">`;
        pieces.push(`</${tags[key]}>`);
      } else {
        if (!close && key !== 'hr') {
          if (stack.length === 16) return body;
          stack.push({ key, index: pieces.length });
        }
        pieces.push(raw);
      }
    }
    return pieces.join('') + body.slice(cursor);
  }

  function communityText(text, bio = false) {
    const seen = new Set();
    const body = escapeHtml(String(text ?? '').replace(/\r\n?/g, '\n'))
      .replace(/(?<!\[)\[\[(player|alliance):([1-9][0-9]{0,9})\]\](?!\])/g, (raw, kind, key) => {
        if (Number(key) > 2147483647 || (!seen.has(raw) && seen.size >= 8)) return raw;
        seen.add(raw);
        return `<span data-community-ref="${kind}:${key}">${raw}</span>`;
      });
    // The span also preserves the first newline that HTML strips after <pre>.
    return `<pre class="community-text" tabindex="0" dir="ltr"><span>${bio ? bioMarkup(body) : body}</span></pre>`;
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
