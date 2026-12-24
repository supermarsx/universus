  // --- One language for the site and the messages -----------------------------

  /**
   * The site keeps its language in a cookie, the account keeps that of emails
   * and SMS. Once per tab they are brought together: a language chosen in this
   * tab goes to the account, otherwise the site follows the account.
   */
  const languageSync = (() => {
    const CHOSEN = 'universus.language';
    const DONE = 'universus.language-synced';
    const read = (key) => { try { return window.sessionStorage.getItem(key); } catch (_) { return null; } };
    const write = (key, value) => { try { window.sessionStorage.setItem(key, value); return true; } catch (_) { return false; } };
    const switches = () => $$('.languages button[name="lang"]');

    /** Before the form leaves the page, also on pages without a session. */
    function watch() {
      switches().forEach((button) => button.addEventListener('click', () => write(CHOSEN, button.value)));
    }

    async function start() {
      const before = read(CHOSEN);
      const chosen = before === language;
      if (read(DONE) === language && !chosen) return;
      const saved = await captureApi('/api/account/language');
      // Another language was chosen meanwhile: the next page brings that one.
      const isLeft = () => read(CHOSEN) !== before;
      if (!saved.ok || isLeft()) return;
      const wanted = saved.value.language;
      const other = switches().find((button) => button.value === wanted);
      if (wanted && wanted !== language && !chosen && other) {
        // Without storage nothing would stop a second switch.
        if (write(DONE, wanted)) other.click();
        return;
      }
      if (wanted !== language && !(await captureApi('/api/account/language', { method: 'PUT', body: jsonBody({ language }) })).ok) return;
      if (isLeft()) return;
      write(CHOSEN, '');
      write(DONE, language);
    }

    /** The same choice, made in another window. */
    return { watch, start, choose: (tag) => write(CHOSEN, tag) };
  })();

