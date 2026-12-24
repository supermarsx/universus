
  // --- What this device remembers about moving pictures -----------------------
  // For pages without a session, which know no account. Only a choice made by
  // hand sets the cookie: the button of the sky, or the setting of the account,
  // which counts with a session and renews the cookie (`motion_setting.js`).

  const motionChoice = (() => {
    const secure = window.location.protocol === 'https:';
    const NAME = `${secure ? '__Host-' : ''}universus_motion`;
    const write = (value, seconds) => { document.cookie = `${NAME}=${value}; Path=/; SameSite=Lax; Max-Age=${seconds}${secure ? '; Secure' : ''}`; };
    return {
      /** 'always', 'still', or nothing: then it is as the device asks. */
      get: () => document.cookie.split('; ').map((entry) => entry.split('=')).find(([name]) => name === NAME)?.[1].match(/^(?:always|still)$/)?.[0] ?? '',
      set(value) { write(value, 31536000); },
      forget() { write('', 0); }
    };
  })();
