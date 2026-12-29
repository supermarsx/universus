import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const common = read('src/client/people/common.js');
const detail = read('src/client/people/player.js');
const list = read('src/client/people/players.js');
const target = {id: 21, username: '<img>', universeId: 2, shardId: 'west',
  leaderboardHidden: false, leaderboardRank: 4, canManageLeaderboard: true};

function fixture(manage = true, locale = 'en-US') {
  const calls = [];
  const texts = JSON.parse(read('locales/' + locale + '/people.json'));
  const env = {
    staffAddress: () => ({searchParams:new URLSearchParams('?shard=west')}), apiPrefix: '/staff', jsonBody: JSON.stringify,
    can: p => p === 'user:read' || (manage && p === 'universe:manage'),
    t: key => texts[key], escapeHtml: text => String(text).replaceAll('<', '&lt;'),
    statusChip: (text, tone) => tone + ':' + text, formatNumber: String,
    shardOf: ({shardId}) => ({shardId}), mayGiveShopItem: () => false,
    act: options => {
      assert.equal(options.tone, 'danger');
      assert.notEqual(options.reason, false);
      assert.equal(options.confirm, options.title);
      assert.ok(options.effect);
      assert.match(options.target, /&lt;img>.*#2/);
      return options.send({commandId:'command', reason:'recorded reason'});
    },
    staffApi: async (path, req) => {
      calls.push([path, req.method, req.headers.shardId, JSON.parse(req.body)]);
      return {ok:true};
    }
  };
  const ui = new Function(...Object.keys(env), [
    common.slice(common.indexOf('  const DAY ='), common.indexOf('  function act(')),
    common.slice(common.indexOf('  const change ='), common.indexOf('  const done =')),
    list.slice(list.indexOf('  function playerRanking('), list.indexOf('  function playerColumns(')),
    detail.slice(detail.indexOf('  function rankingAction('), detail.indexOf('  function passwordOptions(')),
    detail.slice(detail.indexOf('  function playerActionHandlers('), detail.indexOf('  function playerValue(')),
    'ownId = 3; return {playerRanking, rankingControl, changeRanking, playerActionHandlers};'
  ].join('\n'))(...Object.values(env));
  return {...ui, calls, texts};
}

test('hidden excludes stale ranks and unranked is distinct from hidden in every language', () => {
  for (const locale of ['en-US','de-DE','es-ES','pt-PT','fr-FR','it-IT']) {
    const {playerRanking, rankingControl, texts} = fixture(true, locale);
    const hidden = {...target, leaderboardHidden:true};
    assert.equal(playerRanking(target), '#4');
    assert.equal(playerRanking(hidden), 'warn:' + texts['people.ranking.hidden']);
    assert.equal(playerRanking({...target, leaderboardRank:null}), texts['people.ranking.unranked']);
    for (const key of ['hidden','unranked','show','hide','show_effect','hide_effect','removed','restored','self']) {
      assert.ok(texts['people.ranking.' + key], locale + ' ' + key);
    }
    assert.ok(rankingControl(target).includes(texts['people.ranking.hide_effect']));
    assert.ok(rankingControl(hidden).includes(texts['people.ranking.show_effect']));
  }
});

test('direct changes require both scoped permission and a known state, including on self', async () => {
  const own = {...target, id:3, roles:['superadmin'], canSelfGrant:true};
  const allowed = fixture();
  for (const [ui,row] of [
    [fixture(false),target], [allowed,{...target,canManageLeaderboard:false}],
    [allowed,{...target,leaderboardHidden:undefined}], [allowed,{...own,canSelfGrant:false}],
    [allowed,{...own,shardId:'east'}], [allowed,{...own,roles:['mod']}]
  ]) {
    assert.equal(ui.rankingControl(row), '');
    await ui.changeRanking(row, assert.fail);
    assert.deepEqual(ui.calls, []);
  }
  assert.ok(allowed.playerActionHandlers(own, {leaderboard:true}).leaderboard);
  assert.match(allowed.rankingControl(own), /data-act="leaderboard"/);
});

test('hide and restore use scoped POST with reason, command ID and confirmed target', async () => {
  const {changeRanking, calls, texts} = fixture();
  for (const hidden of [true,false]) {
    const row = {...target, leaderboardHidden: !hidden, isBot: !hidden};
    const done = await changeRanking(row, (result, message) => { assert.ok(result.ok); return message; });
    assert.equal(done, texts[hidden ? 'people.ranking.removed' : 'people.ranking.restored']);
    assert.deepEqual(calls.shift(), ['/api/admin/users/21/leaderboard', 'POST', 'west',
      {commandId:'command', reason:'recorded reason', hidden}]);
  }
});
