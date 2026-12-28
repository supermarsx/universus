import { readFileSync } from 'node:fs';

// Standalone Chrome fixtures have no asset server. Resolve font URLs from
// the same local files as both sites, leaving other asset fixtures intact.
export function withFonts(css) {
  return css.replace(/static:([a-z0-9_-]+\.woff2)\b/gi, (_, file) => {
    const source = new URL('../crates/app-web-frontend/static/fonts/' + file, import.meta.url);
    return 'data:font/woff2;base64,' + readFileSync(source).toString('base64');
  });
}
