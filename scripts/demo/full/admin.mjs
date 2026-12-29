import { readFileSync } from 'node:fs';

const runtime = readFileSync(new URL('./admin-runtime.js', import.meta.url), 'utf8');

export function adminPictures() {
  const source = readFileSync(new URL('../../../crates/app-admin-web/src/assets.rs', import.meta.url), 'utf8');
  const pictures = [...source.matchAll(/"(\w[\w.-]*\.webp)"/g)].map(([, file]) => file);
  const orders = source.match(/order_portraits!\(([\s\S]*?)\);/)?.[1];
  if (!orders) throw Error('Missing staff order portraits');
  for (const [, name] of orders.matchAll(/"(\w+)"/g)) pictures.push(name + '-128.webp');
  return pictures;
}

// Change the exported copy only. Fail the build if a future version moves the
// session boundary instead of shipping login, passkey or live-session behavior.
function practiceScript(script) {
  let source = script.replaceAll('\r\n', '\n');
  function between(start, end, substitute = '') {
    const from = source.indexOf(start);
    const until = source.indexOf(end, from + start.length);
    if (from < 0 || until < 0) throw Error('Admin demo adapter needs updating at ' + start);
    source = source.slice(0, from) + substitute + '\n' + source.slice(until);
  }
  between('  const SHA_CONSTANTS', '  // --- What is different on the admin site');
  between('  let staffLinkGeneration', '  /** The answer to a list in pages', runtime);
  between('  const typedCode =', '  /** Runs a request for a form');
  between('  async function signOut()', '  function registerStaffViews(page)');
  // The static snapshot contains only base pages and stores its view parameters in the hash.
  between('  const staffRoutes = ', '  // Page routes only.', '  const staffRoutes = {};');
  between('  // Only the chosen tab opens', '  // Keep the authenticated shell.');
  between('  /** Saves the language and opens', '  function start()');
  between("    $$('[data-sign-out]')", "    $('[data-reload]')", '    practiceStaffShell();');
  between('    wireSteps();', '      mountStaffView();', "    startSky();\n    if (document.body.classList.contains('app')) {\n      startNavigation();");
  return source
    .replaceAll('${escapeHtml(apiPrefix)}/assets/', '${escapeHtml(meta("icons").slice(0, -9))}')
    .replace(/const windows = typeof BroadcastChannel[^\n]+/, 'const windows = null;')
    .replace("function sessionEnded() { leaveSession(window.location.pathname); }", "function sessionEnded() { practiceUnavailable(); }")
    .replace("      sessionTimes.learn(value('session-idle'), value('session-ends'));", '');
}

export function adminShell({html,script} = {}) {
  // Keep the same groups, IDs, picker, menu, icons and page-specific contents.
  if (html) html = html
    .replace(/(<meta name="(?:game-url|session-ends|session-idle)" content=")[^"]*/g,'$1')
    .replace(/<button [^>]*id="lock-button"[^>]*>.*?<\/button>/s,
      '<a class="button secondary compact-button" href="../" data-practice-switch>Player demo</a>')
    .replace(/<button [^>]*data-sign-out[^>]*>.*?<\/button>/s,
      '<button type="button" data-practice-reset>Reset demo</button>')
    .replace(/<div class="session-clock".*?<\/div>/s,
      '<small>Practice only · Sample data resets on reload</small>');
  return {html, script:script ? practiceScript(script) : script};
}
