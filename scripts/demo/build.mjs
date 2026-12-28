// Build the static tour without an account, database, network or service credentials.
// Run the production HTML renderers at build time with synthetic view models.
// Only the local interaction controller and photographic effects ship to browsers.
import { readFileSync, writeFileSync, mkdirSync, copyFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runInNewContext } from 'node:vm';

const root = fileURLToPath(new URL('../../', import.meta.url));
const out = resolve(process.argv[2] || join(root, 'dist/demo'));
const player = join(root, 'crates/app-web-frontend');
const admin = join(root, 'crates/app-admin-web');
const source = dir => name => readFileSync(join(dir, name), 'utf8').replaceAll('\r\n', '\n');
const game = source(player), staff = source(admin), demo = source(join(root, 'scripts/demo'));
const save = (path, text) => writeFileSync(join(out, path), text);
for (const dir of ['assets','admin']) mkdirSync(join(out, dir), {recursive:true});

import {formats,stocks,rates,prices,priceAt,production} from './catalogue.mjs';
import {adminTour} from './admin.mjs';
import {spaceViews} from './space.mjs';
import {overview} from './overview.mjs';
const colonies=[['Talos',2,146,8],['Nysa',2,146,6],['Borealis',2,158,13],['Iris',2,180,4],['Cinder',3,41,5],['Mir',3,71,7],['Kepler',4,203,9],['Asterion',5,310,11]];
const worlds=['temperate','ocean','ice','desert','lava','city','rocky','exotic'];
const objects = [...Object.values(formats).flatMap(([, , items])=>Object.keys(items)), 'laser_idle','heavy_idle','gauss_idle','ion_idle','plasma_idle'];
const resources = Object.keys(stocks);
const resourceKeys = resources.map(key => key === 'darkMatter' ? 'dark_matter' : key);
const copy = (path, name) => copyFileSync(join(player, 'static', path), join(out, 'assets', name));
for (const name of ['inter.woff2','archivo.woff2','OFL.txt','inter-OFL.txt']) copy('fonts/' + name,name);
copy('icons.svg','icons.svg');
for (let i=0;i<6;i++) copy(`art/world-${i}.webp`,`world-${i}.webp`);
for (const world of worlds) copy(`../../app-api-gateway/planet_base/${world}-orbit-1280.webp`,world+'.webp');
for (const name of [...objects,...resourceKeys]) {
  for (const width of resourceKeys.includes(name) ? [128] : [128,256,512]) {
    const file = name + '-' + width + '.webp';
    copy('objects/' + file,file);
  }
}
const styles = ['tokens','base','shell','page_head','components','gameplay','portrait_light','resource_pictures']
  .map(name => game('src/styles/' + name + '.css')).join('\n');
const exported = (styles + staff('src/styles/admin.css')).replace(/url\(static:([\w.-]+)\)/g, (_,file) => {
  if (file.endsWith('.woff2')) return 'url(' + file + ')';
  if (!/^(?:(?:shipyard-day|defences-day|buildings|research-day|fleet|galaxy|achievements|leaderboard)-(?:960|1920)|goals-a|goals-b|button-grain|brushed-metal)\.webp$/.test(file)) return 'none';
  copy('art/' + file,file);
  return 'url(' + file + ')';
});
save('assets/site.css', exported + '\n' + [demo('tour.css'),demo('space.css'),demo('admin.css')].join('\n'));
save('assets/tour.js', [game('src/client/image_effects.js'),demo('tour.js')].join('\n'));
save('assets/admin.js',demo('admin.js'));
save('assets/player.js', `(() => {
  const {formats,stocks,rates,prices,colonies,worlds}=${JSON.stringify({formats,stocks,rates,prices,colonies,worlds})};
  ${priceAt.toString()}
  ${production.toString()}
  ${demo('player.js')}
})();\n${demo('space.js')}`);

const texts = Object.assign({}, ...['gameplay','shell','commerce','social'].map(key=>JSON.parse(game('locales/en-US/'+key+'.json'))),
  ...['overview','tooltips'].map(key=>JSON.parse(staff('locales/en-US/'+key+'.json'))));
const t = (key, values={}) => {
  const item = texts[key];
  if (!item) throw Error('Missing translation: ' + key);
  const text = typeof item === 'string' ? item : item[values.count === 1 ? 'one' : 'other'];
  return text.replace(/\{(\w+)\}/g,(_,name)=>values[name]);
};
const escapeHtml = text => String(text).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;');
const formatNumber = value => Number(value).toLocaleString('en-US');
const components = game('src/client/components.js');
const shared = game('src/client/gameplay/shared.js');
function renderer(source, name) {
  const start = source.indexOf('  function ' + name + '(');
  const end = source.indexOf('\n  }\n',start);
  if (start < 0 || end < 0) throw Error('Missing renderer ' + name);
  return source.slice(start,end+4);
}
const catalogue = [...objects,...resourceKeys].map(name=>name+':p').join(' ');
const portrait = game('src/client/gameplay/art.js').replace('@objects@','demo|' + catalogue);
const {icon,orderCard,statusChip,dataTable,art} = runInNewContext([
  portrait, components.slice(0,components.indexOf('  const BOT_MARK')),
  renderer(components,'dataTable'), renderer(components,'costList'), renderer(shared,'orderCard'),
  '({icon,orderCard,statusChip,dataTable,art})'
].join('\n'), {
  escapeHtml,formatNumber,t,numeric:Number,meta:()=> 'assets/icons.svg',
  RESOURCE_LABELS:Object.fromEntries(resources.slice(0,4).map(name=>[name,()=>t('shell.resource.' + name)])),
  thingLink:(_,name)=>escapeHtml(name),facilityDestination:()=>null
});
const figures = {
  players:1482, online:169, activeToday:517, registeredToday:24, banned:3, planets:5180,
  fleets:{inFlight:341}, tasks:{waiting:6}, mail:{waiting:2}, orders:{open:428}
};
async function dashboard() {
  let load;
  const root = {};
  runInNewContext(staff('src/client/overview.js'), {
    registerView:(_,fn)=>{load=fn;}, can:()=>true, staffApi:async path => {
      if (path === '/api/admin/waiting') return {cases:3, appeals:1};
      if (path === '/api/admin/dashboard') return figures;
      throw Error('Unexpected dashboard dependency');
    },
    $:()=>({addEventListener(){}}), $$:()=>[], icon, statusChip, t, escapeHtml,
    formatNumber, formatDateTime:()=> '14:30 UTC · sample data', tipText:x=>x,tipWord:x=>x,finish(){}
  });
  await load(root);
  return root.innerHTML;
}
const players = [
  ['Kestrel','Lyra','Aurora',17978240,'Online'],['Mira','Orchid','Aurora',15288590,'Online'],
  ['Northwind','Lyra','Aurora',13689150,'Away'],['Vela','Orchid','Aurora',12845320,'Online'],
  ['Aster','Drift','Aurora',11506591,'Online'],['Horizon','Drift','Aurora',10597841,'Away'],
  ['Solace','Lyra','Aurora',9518205,'Vacation'],['Nightingale','Orchid','Aurora',8230004,'Away']
];
const table = (caption, labels, rows) => dataTable({caption,rows,
  columns:labels.map((label,i)=>({label,value:r=>typeof r[i]==='number'?formatNumber(r[i]):r[i]})),
  isOwn:r=>r.includes('Vela')
});
function cards(page) {
  const [,kind,items] = formats[page];
  const unit = kind === 'unit';
  const action = unit ? 'Build' : kind === 'tech' ? 'Research' : 'Upgrade';
  return '<ul class="order-grid">' + Object.entries(items).map(([key,[level,metal,crystal,deuterium=0,energy=0]])=>{
    const title = t('gameplay.'+kind+'.'+key);
    const about = t('gameplay.'+kind+'_about.'+key);
    return orderCard({key, title, about, level, symbol:kind[0]+'-'+key, cost:{metal,crystal,deuterium,energy},
      forecastTime:'<span class="order-time">'+icon('clock')+'<span data-time></span></span>',
      body:unit?`<label class="batch">Quantity<input type="number" min="1" max="1000000" value="1" inputmode="numeric" data-quantity aria-label="${escapeHtml(title)} quantity"></label>`:'',
      badge:'<span class="level-chip">'+t(unit?'gameplay.owned':'gameplay.level',{amount:level,level})+'</span>',
      action:`<button data-action="${action}">${icon(unit?'shipyard':'upgrade')}${action}${unit?'':' to '+(level+1)}</button>`});
  }).join('') + '</ul>';
}
const nav = (id,name,key=id) => `<a class="nav-link" href="#${id}" data-page="${id}">${icon(key)}<span>${name}</span></a>`;
const playerViews = Object.entries(formats).map(([id,[label]])=>[id,label,id,cards(id)]);
playerViews.unshift(['overview','Overview','overview',overview(icon,colonies)]);
playerViews.push(...spaceViews({icon,table,formatNumber,escapeHtml,formats,colonies,players,portrait:key=>art.html(key,{size:88,catalogue:true})}));
const badgeSource = game('src/client/social/badge_art.js');
const goalPicture = runInNewContext(badgeSource.slice(0,badgeSource.indexOf('  // Medal photographs')) + '\ngoalPicture');
const goals = ['first_fleet','first_colony','architect','million_metal','scholar','shipwright','alliance_member'];
const unlocked = goals.map(code => `<div class="demo-rate">${goalPicture({code})}<div><b>${escapeHtml(t('social.achievement.'+code+'.name'))}</b>
  <p>${escapeHtml(t('social.achievement.'+code+'.description'))}</p></div><strong>${icon('check')} Earned</strong></div>`).join('');
playerViews.push(['achievements','Achievements','trophy',`<section class="panel"><div class="panel-heading"><h2>Daily check-in</h2><button data-claim>Claim reward</button></div><p>${icon('darkMatter')} 10 Dark Matter</p><small>One claim per day. Resets at 00:00 UTC.</small></section><section class="panel"><h2>Achievement highlights</h2>${unlocked}</section>`]);
playerViews.push(['leaderboard','Leaderboard','ranking','<section class="panel">'+table('Aurora · Players',['Rank','Name','Alliance','Score'],players.map(([name,group,,points],i)=>[i+1,name,group,points]))+'</section>']);
const adminViews = await adminTour({staff,icon,statusChip,t,escapeHtml,formatNumber,table,players,figures,dashboard,colonies,stocks,rates,formats});
const bar = resources.map((key,i)=>{
  const label=t('shell.resource.' + resourceKeys[i]);
  return `<li class="resource resource-${key}" title="${label}">${icon(key)}<span class="resource-label">${label}</span>
    <strong data-stock="${key}" data-start="${stocks[key]}">${formatNumber(stocks[key])}</strong>
    <small data-rate>${i<3?'+'+formatNumber(rates[key])+'/h':i===3?'Surplus':'Dark Matter'}</small></li>`;
}).join('');
for (const [isAdmin, views] of [[false,playerViews],[true,adminViews]]) {
  const assets = isAdmin ? '../assets/' : 'assets/';
  const links = views.map(([id,name,key])=>nav(id,name,key));
  const other = isAdmin ? '<a href="../">Player demo</a>' : '<a href="admin/">Admin demo</a>';
  const content = views.map(([id,name,,body],i)=>`<section data-view="${id}"${i?' hidden':''}>
    ${isAdmin ? '<h1>'+name+'</h1>' : id==='overview'?'':`<div class="page-head" data-head="${id}"><div class="page-picture"></div>
      <div class="page-words"><h1>${name}</h1><p class="page-place">Aurora · Talos [2:146:8]</p></div></div>`}
    ${body}</section>`).join('\n');
  const picker = `<div class="demo-account"><strong>Vela <span>· Orchid</span></strong><a href="#leaderboard">#4 / 893</a>
  <select aria-label="Active planet" data-world-picker>${colonies.map(([name,...coords],i)=>`<option value="${i}">${name} [${coords.join(':')}]</option>`).join('')}</select></div>`;
  const html = `<!doctype html>
<html lang="en-US"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'none'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Universus · ${isAdmin?'Admin':'Player'} demo</title>
<link rel="icon" href="assets/crystal-128.webp">
<link rel="stylesheet" href="assets/site.css"><script defer src="assets/tour.js"></script><script defer src="assets/${isAdmin?'admin':'player'}.js"></script></head>
<body class="app${isAdmin?' admin':''}"><a class="skip-link" href="#main">Skip to content</a>
<header class="deck"><a class="brand" href="#${views[0][0]}">${icon('brand')}<span>Universus</span></a>
${isAdmin ? '<strong class="staff-area">Administration</strong>' : '<ul class="resource-bar">'+bar+'</ul>'}
<div class="deck-tools">${statusChip('Demo','info')}${other}</div></header>
<div class="frame"><nav class="rail" aria-label="Main"><div class="rail-links"><h2 class="nav-heading">${isAdmin?'Administration':'Empire'}</h2>${links.join('')}</div></nav>
<main id="main" tabindex="-1">${isAdmin?'':picker}${content}</main></div>
<nav class="tab-bar" aria-label="Quick access"><ul>${links.map(link=>'<li>'+link+'</li>').join('')}</ul></nav>
<footer class="demo-bottom"><span role="status" data-feedback>${isAdmin?'Practice only · Changes reset on reload':'Practice · Accelerated orders · Aurora 2×'}</span><button class="secondary compact-button" data-reset>Reset demo</button></footer>
</body></html>`;
  save(isAdmin?'admin/index.html':'index.html',html.replaceAll('assets/',assets).replaceAll('/static/object-',assets).replaceAll('.demo.webp','.webp'));
}
