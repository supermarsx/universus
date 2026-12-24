// What the device of a visitor asks for. Every browser test says it for each
// tab: otherwise the settings of the computer that runs the tests would decide
// whether pages move and whether there is a space behind them, and Windows
// answers by the kind of session. Both ways are run with the settings
//   MOTION        reduce or no-preference (the default)
//   TRANSPARENCY  reduce or no-preference (the default)
const { MOTION = 'no-preference', TRANSPARENCY = 'no-preference' } = process.env;

const USUAL = {
  'prefers-reduced-motion': MOTION, 'prefers-reduced-transparency': TRANSPARENCY,
  'prefers-contrast': 'no-preference', 'forced-colors': 'none'
};

/**
 * `cdp` sends a command to a tab. `wishes` are features that differ from the
 * usual ones; the next call without them takes them back.
 */
export const setDevice = (cdp, wishes = {}, media = '') => cdp('Emulation.setEmulatedMedia', {
  media, features: Object.entries({ ...USUAL, ...wishes }).map(([name, value]) => ({ name, value }))
});
