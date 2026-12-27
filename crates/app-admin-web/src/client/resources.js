  // Serve the same square photographs as the game under the staff asset base.
  const art = {
    resourceUrl(name) {
      const key = name === 'darkMatter' ? 'dark_matter' : name;
      if (!['metal', 'crystal', 'deuterium', 'energy', 'dark_matter'].includes(key)) return '';
      return escapeHtml(meta('icons').replace(/icons[.]svg$/, key + '-128.webp'));
    }
  };
