  // --- The menu of languages --------------------------------------------------
  // The page brings a closed `details` with a button for each language, which
  // works without scripts. This adds the keys, closes the menu again, and tells
  // the other windows of the site. Both sites have it; it stores nothing.

  const languageMenu = (() => {
    const windows = typeof BroadcastChannel === 'function' ? new BroadcastChannel('universus.language') : null;
    const buttons = () => $$('.languages button[lang]');
    /** The first letter without its accent, so that "e" finds "Español" as well as "English". */
    const letter = (text) => text.trim().normalize('NFD').charAt(0).toLowerCase();

    function wire(menu, choose) {
      const summary = $('summary', menu);
      const choices = $$('button[lang]', menu);
      const close = (back) => {
        menu.open = false;
        if (back) summary.focus({ preventScroll: true });
      };
      const open = (last) => {
        menu.open = true;
        (last ? choices.at(-1) : choices.find((choice) => choice.getAttribute('aria-current')) || choices[0]).focus({ preventScroll: true });
      };
      summary.addEventListener('click', (event) => {
        event.preventDefault();
        if (menu.open) close(true);
        else open();
      });
      menu.addEventListener('keydown', (event) => {
        if (event.ctrlKey || event.altKey || event.metaKey) return;
        const at = choices.indexOf(document.activeElement);
        let next = null;
        if (event.key === 'Escape' && menu.open) close(true);
        else if (at < 0) {
          if (!['ArrowDown', 'ArrowUp'].includes(event.key)) return;
          open(event.key === 'ArrowUp');
        } else if (event.key === 'ArrowDown') next = choices[(at + 1) % choices.length];
        else if (event.key === 'ArrowUp') next = choices.at(at - 1);
        else if (event.key === 'Home') [next] = choices;
        else if (event.key === 'End') next = choices.at(-1);
        else if (event.key.length === 1 && event.key !== ' ') {
          // On from the present one, and round again.
          next = [...choices.slice(at + 1), ...choices.slice(0, at + 1)].find((choice) => letter(choice.textContent) === letter(event.key));
          if (!next) return;
        } else return;
        event.preventDefault();
        event.stopPropagation();
        next?.focus();
      });
      // The shade behind the sheet of a phone belongs to the menu, but not to its list.
      document.addEventListener('pointerdown', ({ target }) => {
        if (menu.open && !(menu.contains(target) && target.closest('summary, .language-list'))) close();
      });
      menu.addEventListener('focusout', ({ relatedTarget }) => {
        if (menu.open && relatedTarget && !menu.contains(relatedTarget)) close();
      });
      choices.forEach((choice) => choice.addEventListener('click', (event) => {
        // Sent by the form itself, because the way without a new page failed.
        if (choice.form?.dataset.plain) return;
        event.preventDefault();
        const inside = menu.contains(document.activeElement);
        close(inside);
        if (choice.lang !== language) choose(choice);
      }));
    }

    /**
     * `choose` gets the button of a new language. `follow` gets the language that
     * was chosen in another window.
     */
    function start({ choose, follow }) {
      $$('.languages details').forEach((menu) => wire(menu, choose));
      windows?.addEventListener('message', ({ data }) => {
        if (data !== language && buttons().some((button) => button.lang === data)) follow(data);
      });
    }

    return { start, tell: (tag) => windows?.postMessage(tag) };
  })();

