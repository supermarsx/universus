// The steps in their order. Each has an id, a name, the requirements of the
// mandatory table (specification/test-scenarios.md, TST-007) that it proves, the
// steps it builds on, and `run`.
import accounts from './accounts.mjs';
import empire from './empire.mjs';
import war from './war.mjs';
import trade from './trade.mjs';
import assistants from './assistants.mjs';
import operate from './operate.mjs';

// The sign-in provider needs some minutes for its first start; meanwhile others play.
const [provider, others] = [accounts.filter(({ id }) => id === 'provider'), accounts.filter(({ id }) => id !== 'provider')];

export const STEPS = [...others, ...empire, ...provider, ...war, ...trade, ...assistants, ...operate];
