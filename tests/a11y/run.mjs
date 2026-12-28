// Accessibility of both sites, on the real services of a disposable database:
//
//   cargo build --locked --bins
//   SCRIPT=a11y/run.mjs cargo run --locked -p app-admin-web --example admin-configuration
//
// Needs Docker, Node.js 22 and Chrome, and AXE with the path of axe.min.js.
// PART=walk, keyboard, tooltips, notices, language, forecast, looks, pictures or guides runs one part.
import { counts, one, sql } from '../admin-configuration/driver.mjs';
import { RUN, makeWorld, sameWorld } from './world.mjs';

const { PART } = process.env;
if (PART && !['walk', 'keyboard', 'tooltips', 'notices', 'language', 'forecast', 'looks', 'pictures', 'guides'].includes(PART)) throw Error(`there is no part ${PART}`);
const part = (name) => !PART || PART === name;
// These walks open hundreds of pages as one player, including the first
// visit of freshly registered accounts. Keep the disposable stack in its
// post-onboarding state throughout. quick-start.test.mjs tests the tour itself.
const quota = "WHERE parameter_key = 'limits.requests_per_minute'";
const tour = "WHERE parameter_key = 'navigation.quick_start_automatic'";
const priorLimit = await one(`SELECT current_value::integer FROM config_parameters ${quota}`);
const priorTour = await one(`SELECT current_value FROM config_parameters ${tour}`);
if (!/^\d+$/.test(priorLimit) || !['true', 'false'].includes(priorTour)) throw Error('Missing accessibility fixture settings');
async function settings(limit, automatic) {
  await sql(`UPDATE config_parameters SET current_value = '${limit}' ${quota};
    UPDATE config_parameters SET current_value = '${automatic}' ${tour}`);
}

try {
  await settings(100000, false);
  if (part('guides')) await (await import('./guides.mjs')).guides();
  if (part('pictures')) await (await import('./pictures.mjs')).pictures();
  if (part('language')) await (await import('./language.mjs')).language();
  if (part('forecast')) await (await import('./forecast.mjs')).forecast();
  if (part('looks')) await (await import('./looks.mjs')).looks();
  if (part('walk') || part('keyboard') || part('tooltips') || part('notices')) {
    const world = process.env.RUN ? await sameWorld() : await makeWorld();
    console.log(`RUN=${RUN}`);
    if (part('tooltips')) await (await import('./tooltips.mjs')).tooltips();
    if (part('notices')) await (await import('./notices.mjs')).notices();
    if (part('walk')) await (await import('./walk.mjs')).walk(world);
    if (part('keyboard')) await (await import('./keyboard.mjs')).keyboard(world);
  }
} finally {
  await settings(priorLimit, priorTour);
}
console.log(`${counts.checks} checks, ${counts.failures} failed`);
process.exit(counts.failures ? 1 : 0);
