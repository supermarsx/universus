  // --- Answers of the API kept in memory --------------------------------------

  /**
   * The last answers of the API, so that a page seen before stands there at once
   * (UIX-018). They live in the memory of this document and nowhere else, and go
   * with the session.
   *
   * Only a "pass", the drawing of a page by `showView`, gets a kept answer. Each
   * old one is asked for again at the same moment, and the page is drawn a
   * second time if something changed. Everything else asks the server.
   */
  answers = (() => {
    /** This old, an answer needs no second question. */
    const FRESH = 3000;
    /** The answers that came with the document. They wait for the scripts. */
    const FRESH_FROM_DOCUMENT = 10000;
    const LONGEST = 30 * 60000;
    const MOST = 150;
    const MOST_TEXT = 6e6;
    /** Sign-in, consents, access of assistants and payments are always asked for. */
    const NEVER = /^\/api\/(auth|privacy|mcp|payments|funding|support|account\/phone|alliance\/operations|reports\/espionage\/\d+)(\/|\?|$)/;
    /** These count from the moment of the answer. */
    const COUNTS_DOWN = /^etaSeconds$|InSeconds$/;

    const kept = new Map();
    const running = new Map();
    /** Goes up with every change and event: what was asked before it is old. */
    let generation = 0;
    let pass = null;

    const ageOf = (entry) => performance.now() - entry.at;
    const isFresh = (path, entry) => (pass?.trusted.has(path)) || (entry.generation === generation && ageOf(entry) < entry.lasts);

    function find(path) {
      const entry = kept.get(path);
      if (entry && ageOf(entry) > LONGEST) { kept.delete(path); return null; }
      return entry;
    }

    /** A new object each time, with the seconds that are left now. */
    function open({ text, status, at }) {
      const gone = Math.floor((performance.now() - at) / 1000);
      const payload = JSON.parse(text, gone > 0 ? (key, value) => (COUNTS_DOWN.test(key) && typeof value === 'number' ? Math.max(0, value - gone) : value) : undefined);
      return readAnswer({ ok: status < 400, status }, payload);
    }

    function keep(path, text, status, at = performance.now(), lasts = FRESH, from = generation) {
      if (signedOut || NEVER.test(path) || text.length > MOST_TEXT / 4) return;
      kept.delete(path);
      kept.set(path, { text, status, at, lasts, generation: from });
      let size = [...kept.values()].reduce((total, entry) => total + entry.text.length, 0);
      for (const [oldest, entry] of kept) {
        if (kept.size <= MOST && size <= MOST_TEXT) break;
        kept.delete(oldest);
        size -= entry.text.length;
      }
    }

    /** Requests that are the same and under way are one, unless something changed in between. */
    function ask(path) {
      const same = running.get(path);
      if (same?.generation === generation) return same.answer.then(structuredClone);
      const mine = { generation };
      running.set(path, mine);
      mine.answer = request(path, {}, (text, status, asked) => {
        if (running.get(path) === mine) keep(path, text, status, asked, FRESH, mine.generation);
      }).finally(() => { if (running.get(path) === mine) running.delete(path); });
      return mine.answer;
    }

    /** Asks again for an answer that is shown. Tells whether it is another one now. */
    async function renew(path, before) {
      try { await ask(path); } catch (error) {
        if (!KEPT_REFUSALS.includes(error.status)) return { path, error };
      }
      return { path, isChanged: kept.get(path)?.text !== before };
    }

    return {
      /** A plain question. `fresh` never gets an old answer, for amounts that are counted on from now. */
      read(path, fresh = false) {
        const entry = find(path);
        // The shell starts with what came with the document, once.
        const isFirst = entry?.isFirst && isFresh(path, entry);
        if (entry) entry.isFirst = false;
        if (!entry || !(pass || isFirst) || (fresh && !isFresh(path, entry))) return ask(path);
        if (!isFresh(path, entry) && !pass.renewals.has(path)) {
          pass.oldest = Math.max(pass.oldest, ageOf(entry));
          pass.renewals.set(path, renew(path, entry.text));
        }
        return Promise.resolve().then(() => open(entry));
      },
      /** `trusted`: the paths of answers that were just renewed. */
      begin(trusted = []) {
        pass = { trusted: new Set(trusted), renewals: new Map(), oldest: 0 };
        return pass;
      },
      end(mine) { if (pass === mine) pass = null; },
      /** Asks for what a page is about to need. */
      ahead(paths) {
        paths.forEach((path) => {
          const entry = find(path);
          if (!NEVER.test(path) && !(entry && isFresh(path, entry))) ask(path).catch(() => { /* The page asks again and says what is wrong. */ });
        });
      },
      has: (path) => Boolean(find(path)),
      /** What the server put into the document: `{ path: text }`. */
      fromDocument(found) {
        Object.entries(found).forEach(([path, text]) => {
          keep(path, text, 200, 0, FRESH_FROM_DOCUMENT);
          if (kept.has(path)) kept.get(path).isFirst = true;
        });
      },
      drop: (path) => kept.delete(path),
      /** Something changed: every kept answer may be old now. */
      changed() { generation += 1; },
      clear() { generation += 1; kept.clear(); running.clear(); }
    };
  })();
  signedOutHandlers.add(answers.clear);
