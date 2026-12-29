(() => {
  'use strict';

  const meta = (name) => document.querySelector(`meta[name="${name}"]`)?.content || '';
  const apiPrefix = meta('api-prefix') || '/game-api';
  const language = document.documentElement.lang || 'en-US';
  const $ = (selector, root = document) => root.querySelector(selector);
  const $$ = (selector, root = document) => Array.from(root.querySelectorAll(selector));
  const escapeHtml = (value) => String(value ?? '').replace(/[&<>"']/g, (character) => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'
  })[character]);
  const numeric = (value) => Number.isFinite(Number(value)) ? Number(value) : 0;

  /**
   * The time of the server in milliseconds. The clock of the device may be
   * wrong, so whatever the server times is compared with this one only. The page
   * brings the first time and each answer another; between them the timer of the
   * browser goes on. That timer may stop while the device sleeps.
   */
  const clock = (() => {
    let ahead = Number(meta('server-time')) - performance.now();
    return {
      now: () => performance.now() + ahead,
      /** `date` is the header of an answer to a request sent at `asked`. It has no parts of a second. */
      heard(date, asked) {
        const told = Date.parse(date ?? '');
        if (!Number.isFinite(told)) return;
        const previous = ahead;
        ahead = Math.min(Math.max(ahead, told - performance.now()), told + 1000 - asked);
        // A sleeping device can wake several daylight phases later.
        if (Math.abs(ahead - previous) > 1000 && typeof document !== 'undefined') {
          document.dispatchEvent(new Event('universus:clock'));
        }
      }
    };
  })();
  const serverNow = clock.now;

  // Texts come from text-<language>.js, which is loaded before this script.
  const texts = globalThis.universusText || {};
  const pluralRules = new Intl.PluralRules(language);

  /**
   * The text of a key from locales/. `{names}` in it are replaced by `values`;
   * numbers are written the way the language does. A text with plural forms
   * needs `values.count`. The result is text: escape it before using it as HTML.
   */
  function t(key, values = {}) {
    let text = texts[key];
    if (text && typeof text === 'object') {
      text = text[pluralRules.select(numeric(values.count))] ?? text.other;
    }
    if (typeof text !== 'string') {
      console.error(`Text does not exist: ${key}`);
      return '';
    }
    return text.replace(/\{(\w+)\}/g, (_, name) => typeof values[name] === 'number'
      ? formatNumber(values[name]) : String(values[name] ?? ''));
  }

  const numberFormat = new Intl.NumberFormat(language, { maximumFractionDigits: 2 });
  const compactFormat = new Intl.NumberFormat(language, { notation: 'compact', maximumSignificantDigits: 4 });
  const dateTimeFormat = new Intl.DateTimeFormat(language, { dateStyle: 'medium', timeStyle: 'medium' });
  const formatNumber = (value) => numberFormat.format(numeric(value));
  /** For tight places. Up to five digits are written out. */
  const formatCompact = (value) => Math.abs(numeric(value)) < 100000
    ? formatNumber(value) : compactFormat.format(numeric(value));
  const formatDateTime = (value) => dateTimeFormat.format(new Date(value));
  const signed = (value) => `${numeric(value) >= 0 ? '+' : '−'}${formatNumber(Math.abs(numeric(value)))}`;
  /** The two or three largest units: `2d 4h 12m`, `4m 9s`. */
  const formatDuration = (seconds) => {
    const total = Math.max(0, Math.floor(numeric(seconds)));
    const parts = [
      [Math.floor(total / 86400), 'shell.unit.day'],
      [Math.floor((total % 86400) / 3600), 'shell.unit.hour'],
      [Math.floor((total % 3600) / 60), 'shell.unit.minute'],
      [total % 60, 'shell.unit.second']
    ];
    const first = parts.findIndex(([amount]) => amount > 0);
    if (first < 0) return t('shell.unit.second', { n: 0 });
    return parts.slice(first, first + 3).map(([amount, unit]) => t(unit, { n: amount })).join(' ');
  };
  /** A code of the server in words: its name from the texts, if there is one (`name.metal_mine`), or the code itself. */
  const pretty = (value) => {
    const words = String(value ?? '').replace(/([a-z])([A-Z])/g, '$1 $2').replace(/[_-]+/g, ' ');
    const name = texts[`name.${words.toLowerCase().replace(/ /g, '_').replace(/^armor_/, 'armour_')}`];
    return typeof name === 'string' ? name : words.replace(/^./, (character) => character.toUpperCase());
  };

  /** Longer than the site waits for the gateway, so its answer comes first. */
  const REQUEST_TIMEOUT = 25000;
  /** Refusals of a question that are an answer: there is none, or the rules of the game say no. */
  const KEPT_REFUSALS = [400, 404, 409, 422];
  /** 401 on these means wrong input, not a session that ended. */
  const SIGN_IN_PATHS = /^\/api\/auth\/(login|register|password\/(forgot|reset)|email\/(verify|confirm|undo))$/;
  /** Told once when the session is over: stops timers and connections. */
  const signedOutHandlers = new Set();
  let signedOut = false;

  /** Ends everything that belongs to the session. Without an address the page is loaded again. */
  function leaveSession(address = '') {
    if (signedOut) return;
    signedOut = true;
    signedOutHandlers.forEach((handler) => handler());
    if (address) window.location.assign(address); else window.location.reload();
  }

  // The page and a cookie carry the same mark of the session, which is no
  // secret and opens nothing. Every tab sees the cookie change at once.
  const pageMark = meta('session-mark');
  const cookieMark = () => /(?:^|; )universus_session_mark=([0-9a-f]+)/.exec(document.cookie)?.[1] || '';
  /** Somebody else is signed in now than when this document was made. */
  const sessionChanged = () => pageMark !== '' && cookieMark() !== '' && cookieMark() !== pageMark;
  /** Loads the page as what it is for the session of now. Nothing after it goes on. */
  function startAgain() {
    document.body.hidden = true;
    leaveSession();
    return new Promise(() => {});
  }

  /** Who answers a plain question: the server. `answers.js`, which the admin site does not have, remembers. */
  let answers = { read: (path) => request(path, {}), changed() {} };

  /** The scripts the server has now. Other ones than ours: the next page is loaded whole. */
  let siteVersion = meta('site-version');

  /** Refusals of play until the player has done something about the account. */
  const CONDITION_CODES = ['terms_acceptance_required', 'verification_required'];

  /** Account pages stay: privacy and logging out never depend on conditions. */
  function openConditions() {
    if (!document.body.classList.contains('app') || window.location.pathname.startsWith('/account/')) return;
    leaveSession(`/conditions?next=${encodeURIComponent(`${window.location.pathname}${window.location.search}`)}`);
  }

  function sessionEnded() {
    // Not the player's session, but a look by staff.
    if (meta('staff-view')) return leaveSession('/staff-view?ended=1');
    const here = `${window.location.pathname}${window.location.search}`;
    leaveSession(`/login?ended=1&next=${encodeURIComponent(here)}`);
  }

  /** The reasons that the game itself gives are in the texts. What a person wrote stays as it is. */
  function banReason(reason) {
    const [, check] = /^Automatic check: (.+)$/.exec(reason) || [];
    const key = check && `shell.ban_reason.${check.toLowerCase().replace(/[^a-z]+/g, '_')}`;
    return texts[key] ? t(key) : reason;
  }

  /** Why an account is banned, and until when: only told after the password. */
  function banText({ reason, endsAtUnix }) {
    const until = endsAtUnix
      ? t('shell.error.account_banned_until', { until: formatDateTime(endsAtUnix * 1000) })
      : t('shell.error.account_banned_for_good');
    return reason ? `${until} ${t('shell.error.account_banned_reason', { reason: banReason(reason) })}` : until;
  }

  /** A resource inside a sentence: German writes nouns large, the others do not. Dark Matter is a name. */
  const resourceName = (name) => {
    const label = RESOURCE_LABELS[name]?.() ?? name;
    return language.startsWith('de') || name === 'darkMatter' ? label : label.toLocaleLowerCase(language);
  };
  /** `{ metal: 5 }` as "5 metal". */
  const amountsText = (amounts) => listFormat.format(Object.entries(amounts || {})
    .map(([name, amount]) => `${formatNumber(amount)} ${resourceName(name)}`));

  /** A refusal of the rules, from its code and the facts beside it. */
  function refusalText(code, facts) {
    const values = { ...facts };
    if (facts.unit) values.unit = unitName(facts.unit);
    if (facts.building) values.building = buildingName(facts.building);
    if (facts.technology) values.technology = techName(facts.technology);
    if (facts.retryAfterSeconds) values.wait = formatDuration(facts.retryAfterSeconds);
    if (facts.until) values.until = formatDateTime(facts.until * 1000);
    if (facts.missing) values.missing = amountsText(facts.missing);
    if (facts.missingRequirements) values.missingRequirements = listFormat.format(facts.missingRequirements.map(requirementText));
    if (facts.blockers) {
      values.blockers = facts.blockers.map((item) => (texts[`refusals.blocker_${item.kind}`] ? t(`refusals.blocker_${item.kind}`) : item.message)).join(' ');
    }
    return t(`refusals.${code}`, values);
  }

  function requestError(status, code, serverText, retryAfter, payload) {
    let message;
    if (code === 'universe_outside_hours' && payload?.nextOpenAt) message = t('shell.hours.next', { time: formatDateTime(payload.nextOpenAt * 1000) });
    else if (code === 'account_banned') message = banText(payload || {});
    else if (texts[`shell.error.${code}`]) message = t(`shell.error.${code}`);
    else if (texts[`refusals.${code}`]) message = refusalText(code, payload || {});
    else if (code === 'attack_due' && serverText) message = serverText;
    else if (status === 502) message = t('shell.error.gateway_down');
    else if (status === 503) message = t('shell.error.service_down');
    else if (status === 501) message = t('shell.error.not_built');
    else if (status === 429) {
      message = retryAfter
        ? t('shell.error.too_many_wait', { wait: formatDuration(retryAfter) })
        : t('shell.error.too_many');
    } else if (serverText) message = serverText;
    else message = t('shell.error.unknown', { status: String(status) });
    const error = new Error(message);
    error.outage = (status === 502 && message === texts['shell.error.gateway_down'])
      || (status === 503 && message === texts['shell.error.service_down']);
    error.status = status;
    error.code = code || 'request_failed';
    error.retryAfter = retryAfter;
    error.answer = payload || {};
    return error;
  }

  // A page drawn again between press and release would swallow the click, so
  // the answers a page is drawn from wait for the release. No release is ever
  // waited for longer than a second.
  let press = null;
  document.addEventListener('pointerdown', () => {
    press?.end();
    let end;
    const over = new Promise((resolve) => { end = resolve; });
    const timer = window.setTimeout(end, 1000);
    const mine = { over, end };
    press = mine;
    over.then(() => { window.clearTimeout(timer); if (press === mine) press = null; });
  }, true);
  // The click follows the release at once: draw after it.
  ['pointerup', 'pointercancel'].forEach((name) => document.addEventListener(name, () => { window.setTimeout(press?.end ?? (() => {}), 0); }, true));

  /** For what moves the page: at once, or after the press that is going on. */
  const whenReleased = (run) => { if (press) press.over.then(run); else run(); };

  /**
   * Puts the page to a place in several steps, while it still grows. As soon as
   * the player begins to use the page, `isLeft` says so, and the steps that
   * remain are dropped: they would throw the player back, or move a button away
   * under the finger. Call `stop` after the last step.
   */
  function holdPlace() {
    const page = document.documentElement;
    const watching = new AbortController();
    let isUsed = false;
    let place = window.scrollY;
    // The browser would move along with what grows above. Without that, only the
    // player changes the place, also without an event of a hand: a search in the
    // page, a screen reader.
    page.style.overflowAnchor = 'none';
    const stop = () => { watching.abort(); page.style.overflowAnchor = ''; };
    const use = () => { isUsed = true; stop(); };
    const how = { capture: true, passive: true, signal: watching.signal };
    ['wheel', 'touchstart', 'pointerdown', 'keydown', 'focusin'].forEach((type) => document.addEventListener(type, use, how));
    // A mouse on its way across the page wants nothing yet; one on a control
    // does. A page that moves below a mouse at rest sends events as well.
    document.addEventListener('pointermove', (event) => {
      if ((event.movementX || event.movementY) && event.target.closest?.('a[href], button, input, select, textarea, summary, label')) use();
    }, how);
    const isAt = (top) => Math.abs(window.scrollY - top) < 2;
    // A page that became shorter ends above the place.
    const isCut = () => window.scrollY < place && isAt(page.scrollHeight - page.clientHeight);
    return {
      goTo(top) { window.scrollTo({ top, behavior: 'instant' }); place = window.scrollY; },
      /** The browser itself may have gone to `expected`. */
      isLeft: (expected = place) => isUsed || !(isAt(place) || isAt(expected) || isCut()),
      stop
    };
  }

  /**
   * Calls the game API and returns its data. Throws an Error whose message can
   * be shown, with `status`, `code` and `retryAfter`. `status` is 0 when no
   * answer came. A session that is over leads to the sign-in page.
   *
   * While a page is drawn, a plain question may get the last answer at once
   * (`answers.js`). With `fresh: true` it never does.
   */
  async function api(path, { fresh = false, ...options } = {}) {
    if (!changesSomething(options)) return Object.keys(options).length ? request(path, options) : answers.read(path, fresh);
    try { return await request(path, options); } finally { answers.changed(); }
  }

  const changesSomething = ({ method = 'GET' }) => !['GET', 'HEAD'].includes(method.toUpperCase());

  /** The data of an answer, or its refusal as an Error. */
  function readAnswer({ ok, status, wait = 0 }, payload, changes = false) {
    if (ok && payload?.success !== false) {
      return payload && Object.prototype.hasOwnProperty.call(payload, 'data') ? payload.data : payload;
    }
    const code = status === 504 && changes ? 'timeout_change' : payload?.code;
    // Other pages than those of the account make no sense until it opens.
    const updating = status === 503 && code === 'universe_maintenance' &&
      typeof playerUpdates !== 'undefined' && document.body.classList.contains('app');
    if (UNIVERSE_SHUT[code] && !updating && (code !== 'universe_outside_hours' || document.body.classList.contains('app'))) showUniverseShut(payload);
    if (CONDITION_CODES.includes(code)) openConditions();
    const error = requestError(status, code, payload?.error, wait, payload);
    error.challenge = payload?.challenge;
    throw error;
  }

  // `attack_due`: an attack lands at this planet just now, and nothing has
  // happened to the order. It is given again, as it was and with its id, until
  // the attack is over. No other refusal says that nothing happened.
  const DUE_PAUSE = 1000;
  const DUE_LIMIT = 5000;
  /** Counts the pages the player has left. An order is not repeated after that. */
  let pagesLeft = 0;
  window.addEventListener('pagehide', () => { pagesLeft += 1; });

  /** Asks the server. `heard` gets the text of an answer that may be shown again. */
  async function request(path, options, heard) {
    if (!changesSomething(options)) {
      const read = () => ask(path, options, heard);
      return typeof playerUpdates === 'undefined' ? read() : playerUpdates.read(path, read);
    }
    const releaseForm = holdSubmittedForm();
    const here = pagesLeft;
    let end = 0;
    try {
      for (;;) {
        try { return await ask(path, options, heard); } catch (error) {
          if (error.status !== 503 || error.code !== 'attack_due') {
            if (typeof playerUpdates !== 'undefined') playerUpdates.refused(path, error);
            throw error;
          }
          end ||= performance.now() + DUE_LIMIT;
          const left = end - performance.now();
          if (left <= 0) throw error;
          await new Promise((resolve) => { window.setTimeout(resolve, Math.min(DUE_PAUSE, left)); });
          if (signedOut || pagesLeft !== here) throw error;
        }
      }
    } finally { releaseForm(); }
  }

  /** One request and its answer. */
  async function ask(path, options, heard = () => {}) {
    // Another tab signed in as somebody else: nothing of theirs belongs here.
    if (sessionChanged()) return startAgain();
    const { timeout = REQUEST_TIMEOUT, ...init } = options;
    const headers = new Headers(init.headers || {});
    headers.set('Accept', 'application/json');
    if (meta('staff-view') && meta('view-mark')) headers.set('X-View-Mark', meta('view-mark'));
    if (init.body && !headers.has('Content-Type')) headers.set('Content-Type', 'application/json');
    const changes = changesSomething(init);
    const controller = new AbortController();
    const timer = window.setTimeout(() => controller.abort(), timeout);
    try {
      const asked = performance.now();
      const sendRequest = typeof staffRequest === 'function' ? staffRequest : fetch;
      const response = await sendRequest(`${apiPrefix}${path}`, {
        ...init, headers, credentials: 'same-origin', signal: controller.signal
      });
      clock.heard(response.headers.get('date'), asked);
      const known = siteVersion;
      // Versions before this header do not name themselves: the server may go
      // back to one. A refusal without it can come from something in between.
      siteVersion = response.headers.get('x-site-version') || (response.ok && known ? 'unnamed' : known);
      if (known && siteVersion !== known && siteVersion !== meta('site-version')) document.dispatchEvent(new Event('universus:version'));
      const isJson = (response.headers.get('content-type') || '').includes('application/json');
      const text = isJson ? await response.text() : '';
      let payload = null;
      if (isJson) {
        try { payload = JSON.parse(text); }
        catch (error) { if (![502, 503].includes(response.status)) throw error; }
      }
      if (!changes && press) await press.over;
      if (sessionChanged()) {
        if ((path === '/api/achievements/worlds/enter' || path === '/api/lobby/enter') && response.ok) {
          leaveSession('/overview');
          return new Promise(() => {});
        }
        return startAgain();
      }
      if (response.status === 401 && !SIGN_IN_PATHS.test(path) && document.body.classList.contains('app')) {
        sessionEnded();
      }
      if (isJson && (KEPT_REFUSALS.includes(response.status) || (response.ok && payload?.success !== false))) heard(text, response.status, asked);
      try {
        return readAnswer({ ok: response.ok, status: response.status, wait: numeric(response.headers.get('retry-after')) }, payload, changes);
      } catch (error) {
        error.updating = response.headers.get('x-universus-update') === '1';
        if (error.updating) document.dispatchEvent(new Event('universus:updating'));
        throw error;
      }
    } catch (error) {
      if (sessionChanged()) return startAgain();
      if (error.status !== undefined) throw error;
      const code = controller.signal.aborted
        ? (changes ? 'timeout_change' : 'gateway_timeout')
        : (navigator.onLine ? 'unreachable' : 'offline');
      throw requestError(0, code);
    } finally {
      window.clearTimeout(timer);
    }
  }

  // A form whose request is still running cannot be sent again, by whichever
  // handler. `withButtonLock` shows it; this makes sure.
  let submittedForm = null;
  document.addEventListener('submit', (event) => {
    if (event.target.dataset.sending === 'true') {
      event.preventDefault();
      event.stopImmediatePropagation();
      return;
    }
    submittedForm = event.target;
    window.setTimeout(() => { submittedForm = null; }, 0);
  }, true);

  function holdSubmittedForm() {
    const form = submittedForm;
    if (!form || form.dataset.sending === 'true') return () => {};
    form.dataset.sending = 'true';
    return () => { delete form.dataset.sending; };
  }

  async function captureApi(path, options = {}) {
    try { return { ok: true, value: await api(path, options) }; }
    catch (error) { return { ok: false, error: error.message || String(error), code: error.code }; }
  }

  // --- States of a view -----------------------------------------------------

  /** Enough to find the focused control again after its view was rewritten. */
  function describeFocus(target, node = document.activeElement) {
    if (!node || node === target || !target.contains(node)) return null;
    if (node.id) return { selector: `#${CSS.escape(node.id)}`, index: 0 };
    let selector = node.tagName.toLowerCase();
    if (node.name) selector += `[name="${CSS.escape(node.name)}"]`;
    if (node.type === 'radio') selector += `[value="${CSS.escape(node.value)}"]`;
    // What a tooltip says changes with the figures in it.
    Object.entries(node.dataset).filter(([name]) => name !== 'pending' && !name.startsWith('tip')).forEach(([name, value]) => {
      const attribute = name.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`);
      selector += `[data-${attribute}="${CSS.escape(value)}"]`;
    });
    return { selector, index: $$(selector, target).indexOf(node) };
  }

  /** Puts the focus back if rewriting the view lost it. */
  function restoreFocus(target) {
    const kept = target._focus;
    delete target._focus;
    if (!kept || (document.activeElement && document.activeElement !== document.body)) return;
    const matches = $$(kept.selector, target);
    const node = matches[kept.index] || matches[0];
    if (node && !node.disabled) return node.focus({ preventScroll: true });
    // The control is gone or disabled: stay near it, not at the top of the page.
    target.tabIndex = -1;
    target.focus({ preventScroll: true });
  }

  /**
   * The old form stays usable while its view is loaded again, so what is typed
   * or chosen in the meantime has to go on in the new one. Fields without a
   * button to send them save at once, and are left alone.
   */
  function keepTyping(target) {
    const kept = target._typing ||= { loads: 0, fields: new Map() };
    kept.loads += 1;
    if (kept.loads > 1) return;
    kept.note = ({ target: field }) => {
      if (field.name === 'planetId' || field.type === 'file' || !field.form || !$('[type="submit"]', field.form)) return;
      const { selector, index } = describeFocus(target, field);
      const key = field.type === 'radio' ? `radio ${field.name}` : `${selector} ${index}`;
      kept.fields.delete(key);
      kept.fields.set(key, { selector, index, field });
    };
    kept.sent = () => { kept.last = [...kept.fields]; kept.fields.clear(); };
    kept.back = () => { (kept.last || []).forEach(([key, value]) => kept.fields.set(key, value)); };
    kept.moved = () => { target._focus = describeFocus(target); };
    target.addEventListener('input', kept.note);
    target.addEventListener('submit', kept.sent, { capture: true });
    target.addEventListener('universus:refused', kept.back);
    target.addEventListener('focusin', kept.moved);
  }

  function stopTyping(target) {
    const kept = target._typing;
    if (!kept) return;
    kept.loads -= 1;
    const typed = [...kept.fields.values()];
    if (kept.loads < 1) {
      target.removeEventListener('input', kept.note);
      target.removeEventListener('submit', kept.sent, { capture: true });
      target.removeEventListener('universus:refused', kept.back);
      target.removeEventListener('focusin', kept.moved);
      delete target._typing;
    }
    // After the view has wired its new form.
    if (typed.length) queueMicrotask(() => typed.forEach(({ selector, index, field: old }) => {
      const field = $$(selector, target)[index];
      if (field && field !== old) fillAgain(field, old);
    }));
  }

  /** Puts what was typed or chosen into the new field, and tells the page as if the player had done it. */
  function fillAgain(field, { value, checked }) {
    if (field.disabled) return;
    if (['checkbox', 'radio'].includes(field.type)) field.checked = checked;
    else if (field.tagName !== 'SELECT' || [...field.options].some((option) => option.value === value)) field.value = value;
    else return;
    ['input', 'change'].forEach((type) => field.dispatchEvent(new Event(type, { bubbles: true })));
  }

  /** Tells the page that a form still waits for the player. */
  const formRefused = (node) => node.dispatchEvent?.(new Event('universus:refused', { bubbles: true }));

  /**
   * Starts loading a view. The first time it shows `label`; after that the old
   * contents stay until the new ones are there, so nothing jumps.
   */
  function loading(target, label) {
    if (!target) return;
    target._focus ||= describeFocus(target);
    keepTyping(target);
    target.setAttribute('aria-busy', 'true');
    // A message about a finished order would vanish with its form.
    $$('.form-feedback[role="status"], .inline-result[role="status"]', target).forEach((node) => {
      const text = node.textContent.trim();
      if (text && !node.classList.contains('is-error')) notify({ tone: 'good', text });
    });
    // What is shown stays, and stays usable, until the new answers are there.
    if (target.dataset.loaded === 'true') return;
    target.innerHTML = `<div class="loading-state" role="status"><span class="spinner" aria-hidden="true"></span>${escapeHtml(label)}</div>`;
  }

  function finish(target) {
    if (!target) return;
    target.dataset.loaded = 'true';
    if (typeof viewMemory !== 'undefined') viewMemory.finished(target);
    target.setAttribute('aria-busy', 'false');
    restoreFocus(target);
    stopTyping(target);
  }

  /**
   * What was refused because there were too many requests loads by itself once
   * the time the server named is over (UIX-036). Some seconds of chance keep
   * several tabs apart. All parts of a page wait together, and after a few
   * tries only the button is left.
   */
  const AGAIN_TRIES = 4;
  const AGAIN_SPREAD = 4;
  const AGAIN_LONGEST = 120;
  const again = { visit: -1, tries: 0, firedAt: 0, due: 0, waiting: new Map() };

  /** Plans it for `target` and tells the seconds until then, or 0 if the button has to do. */
  function loadAgain(target, error, retry) {
    if (error?.status !== 429 || signedOut || error.retryAfter > AGAIN_LONGEST) return 0;
    const now = performance.now();
    if (again.visit !== pagesLeft) {
      window.clearTimeout(again.timer);
      again.waiting.clear();
      Object.assign(again, { visit: pagesLeft, tries: 0, due: 0 });
    } else if (now - again.firedAt > 2 * AGAIN_LONGEST * 1000 && !again.due) again.tries = 0;
    if (!again.due) {
      if (again.tries >= AGAIN_TRIES) return 0;
      again.tries += 1;
      const wait = (Math.max(1, error.retryAfter || 5) + Math.random() * AGAIN_SPREAD) * 1000;
      again.due = now + wait;
      again.timer = window.setTimeout(() => {
        const waiting = [...again.waiting];
        again.waiting.clear();
        Object.assign(again, { due: 0, firedAt: performance.now() });
        if (signedOut || again.visit !== pagesLeft) return;
        waiting.forEach(([part, load]) => {
          // Another part may have drawn it anew, or the player has pressed the button.
          if (part.isConnected && $('.retry-view', part)) restartView(part, false) || load();
        });
      }, wait);
    }
    again.waiting.set(target, retry);
    return Math.ceil((again.due - now) / 1000);
  }

  function failure(target, error, retry) {
    if (!target) return;
    target.setAttribute('aria-busy', 'false');
    stopTyping(target);
    if (typeof viewMemory !== 'undefined' && viewMemory.failed(target, error)) return;
    delete target.dataset.loaded;
    if (error?.status === 501) {
      target.innerHTML = `<div class="empty-state" role="status">${escapeHtml(t('shell.error.not_built'))}</div>`;
      return restoreFocus(target);
    }
    // Staff who look at a player may not see this. Trying again helps nothing.
    if (error?.code === 'read_only_view') {
      target.innerHTML = `<div class="empty-state" role="status">${escapeHtml(error.message)}</div>`;
      return restoreFocus(target);
    }
    const wait = loadAgain(target, error, retry);
    const outage = error?.outage;
    const heading = outage ? t('shell.view.outage') : t('shell.view.failed');
    target.innerHTML = `<div class="error-state${outage ? ' service-outage' : ''}" role="alert">${outage ? icon('warning') : ''}<strong>${escapeHtml(heading)}</strong><span>${escapeHtml(wait ? t('shell.view.again', { wait: formatDuration(wait) }) : error.message || error)}</span><button type="button" class="secondary retry-view">${escapeHtml(t('shell.view.retry'))}</button></div>`;
    const button = $('.retry-view', target);
    button.addEventListener('click', () => {
      target.focus();
      restartView(target) || retry();
    }, { once: true });
    if (target._focus) {
      delete target._focus;
      button.focus({ preventScroll: true });
    }
  }

  function feedback(form, message, isError = false) {
    const node = $('.form-feedback', form) || form.nextElementSibling;
    if (!node) return;
    node.textContent = message;
    node.classList.toggle('is-error', isError);
    if (isError) formRefused(form);
  }

  /** Runs `task` once however often the button is pressed meanwhile. */
  async function withButtonLock(button, task) {
    if (!button || button.dataset.pending === 'true') return;
    button.dataset.pending = 'true';
    button.setAttribute('aria-disabled', 'true');
    try { await task(); }
    finally {
      button.dataset.pending = 'false';
      button.removeAttribute('aria-disabled');
    }
  }

  /**
   * Lets a form of the server be sent. Its button is off in the page, because
   * without this script nothing would take what was typed: Enter must not throw
   * it away. Call it once the form has its listener.
   */
  function releaseForm(form) {
    $$('button[data-held]', form).forEach((button) => {
      button.disabled = false;
      button.removeAttribute('data-held');
    });
  }

  /** The script came late: puts the cursor there only if the reader has not chosen a place. */
  function focusFirst(input) {
    if (document.activeElement === document.body || !document.activeElement) input.focus();
  }

  // The scripts send every form without an address. If one ever has no listener
  // or its listener fails, the browser must not send it or reload the page.
  window.addEventListener('submit', (event) => {
    if (!event.target.hasAttribute('action')) event.preventDefault();
  });

  function jsonBody(value) {
    return JSON.stringify(value);
  }

  // --- Views ----------------------------------------------------------------

  /**
   * View loaders by `data-view`. Areas add theirs with `registerView`.
   * `live` views rewrite their whole element and may be loaded again at any
   * time: after an event, or when another colony is chosen. A view with
   * `refresh` is told of events by that instead, and loaded for a colony only.
   * `notices` views show some of the player's notices, so those are events too.
   */
  const views = new Map();
  function registerView(name, load, { live = false, refresh = null, notices = false } = {}) {
    views.set(name, { load, live, refresh, notices });
  }

  const safeAssetPath = (value) => {
    const path = String(value || '');
    return /^\/(assets|static)\/[A-Za-z0-9_./-]+$/.test(path) && !path.includes('..') ? path : '';
  };

