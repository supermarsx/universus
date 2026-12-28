// Fictional accounts for capturing the two real sites. Only the single-shard
// admin-configuration launcher creates the disposable stack used here.
import { randomUUID } from 'node:crypto';
import { ADMIN, API, GAME, call, register, signIn, sql } from '../admin-configuration/driver.mjs';
import { comeIn, makeStaff } from '../a11y/world.mjs';
import { formats, stocks } from '../../scripts/demo/catalogue.mjs';

async function disposable() {
  for (const address of [process.env.CONTROL_URL, API, GAME, ADMIN]) {
    if (!/^http:\/\/(?:127\.0\.0\.1|localhost):[0-9]+$/.test(address)) {
      throw Error('Demo capture needs the local admin-configuration test stack.');
    }
  }
  const [[name, marker, count] = []] = await sql(`
    SELECT datname, shobj_description(oid, 'pg_database'), (SELECT count(*) FROM users)
    FROM pg_database WHERE datname=current_database()`);
  if (!/^universus_test_[0-9a-f]{32}$/.test(name) || !/^[0-9a-f]{32}$/.test(marker) || count !== '0') {
    throw Error('Demo capture requires a fresh, empty platform-testkit database.');
  }
  return async () => {
    const [[current, tag] = []] = await sql(`SELECT datname, shobj_description(oid, 'pg_database')
      FROM pg_database WHERE datname=current_database()`);
    if (current !== name || tag !== marker) throw Error('The disposable demo stack has changed.');
  };
}

// Keep levels and quantities shared with the public sample economy.
function levels(...pages) {
  return pages.flatMap(page => Object.entries(formats[page][2]).map(([key, [amount]]) => {
    if (!/^[a-z_]+$/.test(key) || !Number.isSafeInteger(amount)) throw Error('Invalid demo catalogue');
    return (key === 'armour_technology' ? 'armor_technology' : key) + '=' + amount;
  })).join(', ');
}

const neighbours = [
  ['Kestrel', 'Caldera', 3, 875230], ['Mira', 'Halcyon', 6, 730180],
  ['Northwind', 'Borealis', 11, 681045], ['Vela', 'Talos', 8, 586320],
  ['Aster', 'Cressida', 5, 497160], ['Horizon', 'Pelagos', 13, 420491],
  ['Solace', 'Ember', 9, 388724], ['Nightingale', 'Aether', 12, 340212]
];
const colonies = [
  ['Lyra', 2, 151, 6], ['Thalassa', 2, 172, 9], ['Meridian', 2, 223, 7],
  ['Koru', 3, 58, 4], ['Iona', 3, 185, 11], ['Vesper', 4, 17, 8], ['Frostfall', 4, 282, 14]
];

async function request(token, method, path, body) {
  const answer = await call(method, path, { token, body });
  if (answer.status >= 300) throw Error(`${path}: ${answer.status} ${answer.body?.code || ''}`);
  return answer.body?.data;
}

async function community(home) {
  const vela = await signIn('Vela'), mira = await signIn('Mira');
  await request(vela, 'POST', '/api/alliances', {
    name:'Orchid', tag:'ORCH', planetId:home,
    description:'Explorers of the Perseus Arm. We chart new systems and protect the shipping lanes between our colonies.'
  });
  await request(vela, 'POST', '/api/alliance/invitations', {username:'Mira'});
  const [invite] = await request(mira, 'GET', '/api/alliance/my-invitations');
  await request(mira, 'POST', `/api/alliance/my-invitations/${invite.id}/accept`);
  await request(mira, 'POST', '/api/messages/send', {
    commandId:randomUUID(), to:'Vela', subject:'Survey of the outer ring',
    body:'The surveyors are back from Lyra. I marked two quiet corridors through the debris field for our next convoy.'
  });
  const rooms = await request(vela, 'GET', '/api/chat/channels');
  for (const room of (rooms.channels || rooms).filter(room => ['global','alliance'].includes(room.kind))) {
    const messages = room.kind === 'alliance' ? [
      [mira, 'The return route from Lyra is clear.'],
      [vela, 'Thanks, Mira. Our first convoy leaves Talos at sunset.']
    ] : [
      [mira, 'Any navigators headed out to the Perseus Arm?'],
      [vela, 'We have room for two more surveyors. Meet us at Talos.']
    ];
    for (const [token, text] of messages) {
      await request(token, 'POST', `/api/chat/channels/${room.id}/lines`, {commandId:randomUUID(), text});
    }
  }
  await request(vela, 'POST', '/api/fleet/send', {
    commandId:randomUUID(), originPlanetId:String(home), mission:'transport', speedPercent:30,
    targetKind:'planet', targetGalaxy:2, targetSystem:151, targetPosition:6,
    ships:[{shipType:'largeCargo', count:12}], cargo:{metal:180000, crystal:85000}
  });
}

export async function prepare() {
  const check = await disposable();
  // The recorder opens every page and every colony in a single minute.
  await sql("UPDATE config_parameters SET current_value='100000' WHERE parameter_key='limits.requests_per_minute'");
  await sql("UPDATE universes SET name='Aurora', speed=2, fleet_speed_multiplier_milli=2000 WHERE id=1");
  const ids = {};
  for (const [name] of neighbours) ids[name] = await register(name, 1);
  const vela = ids.Vela;
  // Move everyone away from the destination before filling the system.
  await sql(`BEGIN;
    UPDATE users SET profile_views=CASE WHEN username='Vela' THEN 1284 ELSE 27*id END, quick_start_seen=TRUE, created_at=now()-interval '180 days' WHERE universe_id=1;
    UPDATE planets SET galaxy=9, system=499, position=id%15+1 WHERE universe_id=1;
    ${neighbours.map(([name, planet, slot, score]) => `
      UPDATE planets SET name='${planet}', galaxy=2, system=146, position=${slot},
        fields_base=245, diameter=15652, metal_mine=22, crystal_mine=18, solar_plant=23,
        deuterium_synthesizer=16, robotics_factory=10, shipyard=9, research_lab=10,
        visual_seed=${82743 + slot} WHERE user_id=${ids[name]};
      UPDATE player_scores SET total_score=${score}, economy_score=${Math.floor(score*.6)},
        research_score=${Math.floor(score*.2)}, military_score=${score-Math.floor(score*.6)-Math.floor(score*.2)}
        WHERE user_id=${ids[name]};`).join('\n')}
    UPDATE planets SET ${levels('buildings','shipyard','defences')}, temperature=38, temperature_min=-2,
      metal=${stocks.metal}, crystal=${stocks.crystal}, deuterium=${stocks.deuterium}, last_resource_update=now(),
      anti_ballistic_missile=12, interplanetary_missile=8 WHERE user_id=${vela};
    UPDATE research SET ${levels('research')} WHERE user_id=${vela};
    INSERT INTO dark_matter_ledger (universe_id,user_id,amount,balance_after,kind)
      SELECT 1,id,${stocks.darkMatter}-dark_matter,0,'staff_adjustment' FROM users
      WHERE id=${vela} AND dark_matter<>${stocks.darkMatter};
    INSERT INTO planets (user_id,universe_id,name,galaxy,system,position,visual_seed,fields_base,
      metal,crystal,deuterium,metal_mine,crystal_mine,deuterium_synthesizer,solar_plant,metal_storage,
      crystal_storage,deuterium_tank,robotics_factory,research_lab,shipyard,large_cargo,solar_satellite)
    VALUES ${colonies.map(([name,g,s,p],i) =>
      `(${vela},1,'${name}',${g},${s},${p},${40702+i},212,825000,491000,278000,${22-i},${20-i},${17-i},${24-i},9,8,7,9,8,8,48,50)`
    ).join(',')};
    INSERT INTO moons (planet_id,user_id,universe_id,name,diameter,total_fields,metal,crystal,deuterium,
      lunar_base,sensor_phalanx,jump_gate,moon_shipyard,moon_robotics_factory,small_cargo,light_fighter,cruiser,recycler)
    SELECT id,user_id,universe_id,CASE WHEN name='Talos' THEN 'Selene' ELSE 'Lumen' END,
      8200,25,928000,724000,433000,8,6,1,3,4,28,92,16,12 FROM planets
      WHERE user_id=${vela} AND name IN ('Talos','Lyra');
    COMMIT;`);
  const [[home]] = await sql(`SELECT id FROM planets WHERE user_id=${vela} AND name='Talos'`);
  await community(Number(home));
  // Give the bell, inbox and archive distinct states, with real searchable
  // titles and message text. No external delivery jobs are created.
  await sql(`INSERT INTO notifications
    (user_id, notification_type_id, title, message, priority, created_at, is_read, read_at, is_archived, archived_at)
    SELECT ${vela}, t.id, n.title, n.message, t.default_priority, now()-n.age,
           n.seen, CASE WHEN n.seen THEN now()-n.age+interval '2 minutes' END,
           n.filed, CASE WHEN n.filed THEN now()-n.age+interval '3 minutes' END
    FROM (VALUES
      ('building_complete','Solar plant complete','Talos · Solar plant reached level 28.',interval '12 minutes',false,false),
      ('fleet_returned','Convoy returned','Twelve cargo ships returned to Talos from Lyra.',interval '43 minutes',false,false),
      ('research_complete','Plasma technology complete','The research network completed plasma technology level 9.',interval '2 hours',false,false),
      ('shipyard_complete','Surveyors ready','Six new surveyors are ready for duty at Talos.',interval '4 hours',true,false),
      ('building_complete','Crystal mine complete','Lyra · Crystal mine reached level 20.',interval '9 hours',true,false),
      ('fleet_returned','Scouts returned','The scouts are back from the outer ring of Iona.',interval '14 hours',true,false),
      ('research_complete','Impulse drive complete','Impulse drive level 11 is now available across the fleet.',interval '2 days',true,true)
    ) AS n(kind,title,message,age,seen,filed)
    JOIN notification_types t ON t.type_name=n.kind`);
  const pilot=await signIn('Vela');
  await request(pilot,'POST','/api/support/cases',{
    category:'other',subject:'gameplay',details:'Can I recall my transport to Lyra before it arrives?'
  });
  await request(pilot,'POST','/api/player-reports',{
    kind:'player_profile',targetId:ids.Horizon,reason:'spam',note:'Repeated trade offers in the profile.'
  });
  return {
    player:async page => {
      await check();
      await comeIn(page, 'Vela');
    },
    admin:async page => {
      await check();
      const {base} = await makeStaff(page, 'Cassia');
      await sql("UPDATE planets SET name='Altair' WHERE user_id=(SELECT id FROM users WHERE username='Cassia')");
      return base;
    }
  };
}
