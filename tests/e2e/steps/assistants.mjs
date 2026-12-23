// An assistant plays for a player, and one of the staff asks for a change.
import { randomUUID } from 'node:crypto';
import { MCP, MCP_STAFF } from '../stack.mjs';
import { at, landed } from './war.mjs';

/** A program that speaks the protocol of assistants. */
class Assistant {
  constructor(server, token) { Object.assign(this, { address: `${server}/mcp`, token, number: 0 }); }

  async send(method, params, notice = false) {
    const response = await fetch(this.address, {
      method: 'POST', signal: AbortSignal.timeout(60_000),
      headers: {
        'content-type': 'application/json', accept: 'application/json, text/event-stream', authorization: `Bearer ${this.token}`,
        ...(this.session ? { 'mcp-session-id': this.session } : {}), ...(this.version ? { 'mcp-protocol-version': this.version } : {})
      },
      body: JSON.stringify({ jsonrpc: '2.0', method, params, ...(notice ? {} : { id: this.number += 1 }) })
    });
    this.session = response.headers.get('mcp-session-id') || this.session;
    const text = await response.text();
    if (notice) return undefined;
    const lines = text.startsWith('{') ? [text] : text.split(/\r?\n/).filter((line) => line.startsWith('data:')).map((line) => line.slice(5).trim());
    const answer = lines.filter(Boolean).map((line) => JSON.parse(line)).find(({ id }) => id === this.number);
    if (!answer) throw Error(`${method}: ${response.status} ${text.slice(0, 400)}`);
    if (answer.error) throw Error(`${method}: ${JSON.stringify(answer.error)}`);
    return answer.result;
  }

  async start() {
    const { protocolVersion } = await this.send('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'final-journey', version: '1' } });
    this.version = protocolVersion;
    await this.send('notifications/initialized', {}, true);
    return this;
  }

  /** `{ refused, text }` of one tool. */
  async use(name, values) {
    const result = await this.send('tools/call', { name, arguments: values });
    return { refused: Boolean(result.isError), text: (result.content || []).map((part) => part.text || '').join('\n') };
  }
}

/** Adds a rule to what assistants may do, at the page of the staff. */
async function allow(page, id, server, tools) {
  await page.show('assistants', 'policy');
  await page.act('add');
  await page.dialog();
  await page.fill({ '#ask-id': id, '#ask-enabled': true, '#ask-effect': 'allow', [`#ask-servers-${server === 'player' ? 0 : 1}`]: true, '#ask-tools': tools.join('\n') });
  await page.submit('dialog[open] form');
  await page.expect("!document.querySelector('dialog[open]')&&!!document.querySelector('[data-act=save]')", `the rule ${id} is not taken`);
  await page.change('save');
}

export default [
  {
    id: 'assistant', name: 'Build and launch a fleet through an assistant', requirements: ['MCP-009', 'MCP-005', 'MCP-017'], needs: ['economy', 'staff'],
    async run(world) {
      const vera = await world.staff('Vera');
      const ada = await world.player('Ada');
      await allow(vera, 'players-play', 'player', ['build_building', 'send_fleet']);
      await ada.open('/account/assistants');
      await ada.set('main form [name=name]', 'Final journey');
      for (const scope of await ada.js("[...document.querySelectorAll('main input[name=scope]')].map(n=>n.value).filter(v=>/^(empire|fleet):(read|write)$/.test(v))")) await ada.set(`main input[name=scope][value="${scope}"]`, true);
      await ada.submit('main form:has([name=scope])');
      await ada.until("!!document.querySelector('[data-secret] code.secret')||!!document.querySelector('#proof-title')");
      await ada.prove();
      await ada.expect("!!document.querySelector('[data-secret] code.secret')", 'no token');
      const token = await ada.text('[data-secret] code.secret');
      const helper = await new Assistant(MCP, token).start();
      const before = await world.planet('Ada');
      const order = { planetId: before.id, buildingType: 'crystal_mine', commandId: randomUUID() };
      const built = await helper.use('build_building', order);
      world.check('the order is taken', !built.refused, built.text);
      const twice = await helper.use('build_building', order);
      world.check('the same order again is not a second one', (await world.ofPerson('Ada', `SELECT id FROM construction_queue WHERE planet_id = ${before.id} AND building_type = 'crystal_mine'`)).length === 1, twice.text);
      await world.need('the mine is one level higher', async () => (await world.planet('Ada')).crystal_mine, (level) => level === before.crystal_mine + 1, 60_000);
      const target = await world.planet('Dana');
      const flight = { mission: 'transport', planetId: before.id, target: 'planet', galaxy: target.galaxy, system: target.system, position: target.position, ships: { large_cargo: 2 }, metal: 1000, commandId: randomUUID() };
      const sent = await helper.use('send_fleet', flight);
      world.check('the fleet leaves', !sent.refused, sent.text);
      await helper.use('send_fleet', flight);
      const fleets = await world.ofPerson('Ada', `SELECT id, ships, cargo_metal FROM fleets WHERE user_id = ${world.people.Ada.id} AND target_galaxy = ${target.galaxy} AND target_system = ${target.system} AND target_position = ${target.position} AND mission_type = 'transport'`);
      world.check('exactly one fleet', fleets.length === 1 && Number(fleets[0].ships.large_cargo) === 2, fleets);
      await ada.open('/fleet');
      world.check('Ada sees it', await ada.says(at(target)), await ada.text());
      await landed(world, 'Ada', fleets[0].id, 180_000);
      const denied = await helper.use('start_research', { planetId: before.id, techId: 'laser_technology', commandId: randomUUID() }).catch((error) => ({ refused: true, text: error.message }));
      world.check('a tool without a rule is refused', denied.refused, denied.text);
    }
  },
  {
    id: 'approval', name: 'Approve what an assistant of the staff asks', requirements: ['MCP-011'], needs: ['staff', 'assistant'],
    async run(world) {
      const vera = await world.staff('Vera');
      const olga = await world.staff('Olga');
      await vera.show('assistants', 'policy');
      await vera.change('switch', 'staff');
      await allow(vera, 'staff-settings', 'staff', ['set_setting']);
      await olga.show('assistants', 'tokens');
      await olga.set('#token-name', 'Final journey');
      await olga.set('main input[value="settings:write"]', true);
      await olga.submit('form.stacked-form:has(#token-name)');
      await olga.until("!!document.querySelector('[data-secret] code.secret')||!!document.querySelector('#step-up-title')");
      await olga.prove();
      await olga.expect("!!document.querySelector('[data-secret] code.secret')", 'no token');
      const helper = await new Assistant(MCP_STAFF, await olga.text('[data-secret] code.secret')).start();
      const key = 'marketplace.listing_duration_hours';
      const value = () => world.both(`SELECT current_value FROM config_parameters WHERE parameter_key = '${key}'`);
      const before = await value();
      const asked = await helper.use('set_setting', { key, value: '36', reason: 'Final journey', commandId: randomUUID() });
      const requests = await world.both("SELECT id FROM mcp_approvals WHERE tool = 'set_setting' AND status = 'waiting'");
      const id = requests['shard-1'] ?? requests['shard-2'];
      world.check('the change waits for somebody', id !== undefined && JSON.stringify(await value()) === JSON.stringify(before), asked.text);
      await olga.open(`/approvals?request=${id}`);
      world.check('Olga cannot approve her own request', !await olga.has('[data-act=approve]'));
      await vera.open('/approvals');
      await vera.expect(`!!document.querySelector('main a[href*="request=${id}"]')`, 'the request is not on the page');
      await vera.click(`main a[href*="request=${id}"]`);
      await vera.expect("!!document.querySelector('[data-act=approve]')", 'no button to approve');
      await vera.order('approve', undefined);
      const after = await world.soon('the setting is changed in both databases', value, (now) => Object.values(now).every((one) => Number(one) === 36));
      const [row] = await world.rows(requests['shard-1'] !== undefined ? 'shard-1' : 'shard-2', `SELECT status FROM mcp_approvals WHERE id = ${id}`);
      world.check('the request is done', row.status === 'done', { row, after });
      await vera.setting(key);
    }
  }
];
