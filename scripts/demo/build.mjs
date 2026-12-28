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

const formats = {
  buildings: ['Buildings', 'building', {
    metal_mine:[15,26273,6568], crystal_mine:[13,21617,10808], deuterium_synthesizer:[12,29192,9730],
    solar_plant:[16,49263,19705], fusion_reactor:[6,30611,12244,6122], robotics_factory:[8,102400,30720,51200],
    shipyard:[7,51200,25600,12800], research_lab:[8,51200,102400,51200]
  }],
  research: ['Research','tech',{
    energy_technology:[6,0,51200,25600], laser_technology:[7,25600,12800], impulse_drive:[5,64000,128000,19200],
    espionage_technology:[4,3200,16000,3200], computer_technology:[6,0,25600,38400], weapons_technology:[7,102400,25600]
  }],
  shipyard: ['Shipyard','unit',{
    light_fighter:[72,3000,1000], cruiser:[24,20000,7000,2000], battleship:[12,45000,15000],
    bomber:[8,50000,25000,15000], large_cargo:[38,6000,6000], colony_ship:[1,10000,20000,10000]
  }],
  defences: ['Defenses','unit',{
    rocket_launcher:[128,2000], light_laser:[96,1500,500], heavy_laser:[44,6000,2000],
    gauss_cannon:[12,20000,15000,2000], ion_cannon:[32,2000,6000], plasma_turret:[4,50000,50000,30000]
  }]
};
const objects = [...Object.values(formats).flatMap(([, , items])=>Object.keys(items)), 'laser_idle','heavy_idle','gauss_idle','ion_idle','plasma_idle'];
const stocks = {metal:528416, crystal:319500, deuterium:162450, energy:416, darkMatter:675};
const resources = Object.keys(stocks);
const resourceKeys = resources.map(key => key === 'darkMatter' ? 'dark_matter' : key);
const copy = (path, name) => copyFileSync(join(player, 'static', path), join(out, 'assets', name));
for (const name of ['inter.woff2','archivo.woff2','OFL.txt','inter-OFL.txt']) copy('fonts/' + name,name);
copy('icons.svg','icons.svg');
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
  if (!/^(?:(?:shipyard-day|defences-day|buildings|research-day|leaderboard)-(?:960|1920)|button-grain|brushed-metal)\.webp$/.test(file)) return 'none';
  copy('art/' + file,file);
  return 'url(' + file + ')';
});
save('assets/site.css', exported + '\n' + demo('tour.css'));
save('assets/tour.js', game('src/client/image_effects.js') + '\n' + demo('tour.js'));

const texts = Object.assign({}, ...['gameplay','shell'].map(key=>JSON.parse(game('locales/en-US/'+key+'.json'))),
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
const {icon,orderCard,statusChip,dataTable} = runInNewContext([
  portrait, components.slice(0,components.indexOf('  const BOT_MARK')),
  renderer(components,'dataTable'), renderer(components,'costList'), renderer(shared,'orderCard'),
  '({icon,orderCard,statusChip,dataTable})'
].join('\n'), {
  escapeHtml,formatNumber,t,numeric:Number,meta:()=> 'assets/icons.svg',
  RESOURCE_LABELS:Object.fromEntries(resources.slice(0,3).map(name=>[name,()=>t('shell.resource.' + name)])),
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
  ['Kestrel','Lyra','Aurora',397824,'Online'],['Mira','Orchid','Aurora',288590,'Online'],
  ['Northwind','Lyra','Aurora',268915,'Away'],['Vela','Orchid','Aurora',245320,'Online'],
  ['Aster','Drift','Aurora',206591,'Online'],['Horizon','Drift','Aurora',197841,'Away'],
  ['Solace','Lyra','Aurora',168205,'Vacation'],['Nightingale','Orchid','Aurora',130004,'Away']
];
const table = (caption, labels, rows) => dataTable({caption,rows,
  columns:labels.map((label,i)=>({label,value:r=>typeof r[i]==='number'?formatNumber(r[i]):r[i]})),
  isOwn:r=>r.includes('Vela')
});
function cards(page) {
  const [,kind,items] = formats[page];
  const unit = kind === 'unit';
  const action = unit ? 'Build' : kind === 'tech' ? 'Research' : 'Upgrade';
  return '<ul class="order-grid">' + Object.entries(items).map(([key,[level,metal,crystal,deuterium=0]])=>{
    const title = t('gameplay.'+kind+'.'+key);
    const about = t('gameplay.'+kind+'_about.'+key);
    return orderCard({key, title, about, level, symbol:kind[0]+'-'+key, cost:{metal,crystal,deuterium},
      badge:'<span class="level-chip">'+t(unit?'gameplay.owned':'gameplay.level',{amount:level,level})+'</span>',
      action:`<button data-price="${metal},${crystal},${deuterium}" data-action="${action}">${icon(unit?'shipyard':'upgrade')}${action}${unit?'':' to '+(level+1)}</button>`});
  }).join('') + '</ul>';
}
const nav = (id,name,key=id) => `<a class="nav-link" href="#${id}" data-page="${id}">${icon(key)}<span>${name}</span></a>`;
const playerViews = Object.entries(formats).map(([id,[label]])=>[id,label,id,cards(id)]);
playerViews.push(['leaderboard','Leaderboard','ranking','<section class="panel">'+table('Aurora · Players',['Rank','Name','Alliance','Score'],players.map(([name,group,,points],i)=>[i+1,name,group,points]))+'</section>']);
const adminViews = [
  ['overview','Overview','overview',await dashboard()],
  ['players','Players','user','<section class="panel"><label>Find a player <input data-search type="search" autocomplete="off"></label>' +
    table('Aurora · Sample accounts',['Player','Alliance','Universe','Points','Presence'], players) + '</section>'],
  ['universes','Universes','galaxy','<section class="panel">'+table('Universe directory',['Name','State','Players','Speed','Registration'],[
    ['Aurora','Online',893,'2×','Open'],['Mirage','Online',589,'4×','Closed'],['Solstice','Scheduled',0,'1×','Pre-registration']
  ])+'</section>']
];
const bar = resources.map((key,i)=>{
  const label=t('shell.resource.' + resourceKeys[i]);
  return `<li class="resource resource-${key}" title="${label}">${icon(key)}<span class="resource-label">${label}</span>
    <strong data-stock="${key}" data-start="${stocks[key]}">${formatNumber(stocks[key])}</strong>
    <small data-rate>${['+8,400/h','+3,120/h','+1,960/h','Surplus','Dark Matter'][i]}</small></li>`;
}).join('');
for (const [isAdmin, views] of [[false,playerViews],[true,adminViews]]) {
  const assets = isAdmin ? '../assets/' : 'assets/';
  const links = views.map(([id,name,key])=>nav(id,name,key));
  const other = isAdmin ? '<a href="../">Player demo</a>' : '<a href="admin/">Admin demo</a>';
  const content = views.map(([id,name,,body],i)=>`<section data-view="${id}"${i?' hidden':''}>
    ${isAdmin ? '<h1>'+name+'</h1>' : `<div class="page-head" data-head="${id}"><div class="page-picture"></div>
      <div class="page-words"><h1>${name}</h1><p class="page-place">Aurora · Talos [2:146:8]</p></div></div>`}
    ${body}</section>`).join('\n');
  const html = `<!doctype html>
<html lang="en-US"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'none'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Universus · ${isAdmin?'Admin':'Player'} demo</title>
<link rel="icon" href="assets/crystal-128.webp">
<link rel="stylesheet" href="assets/site.css"><script defer src="assets/tour.js"></script></head>
<body class="app${isAdmin?' admin':''}"><a class="skip-link" href="#main">Skip to content</a>
<header class="deck"><a class="brand" href="#${views[0][0]}">${icon('brand')}<span>Universus</span></a>
${isAdmin ? '<strong class="staff-area">Administration</strong>' : '<ul class="resource-bar">'+bar+'</ul>'}
<div class="deck-tools">${statusChip('Demo','info')}${other}</div></header>
<div class="frame"><nav class="rail" aria-label="Main"><div class="rail-links"><h2 class="nav-heading">${isAdmin?'Administration':'Empire'}</h2>${links.join('')}</div></nav>
<main id="main" tabindex="-1">${content}</main></div>
<nav class="tab-bar" aria-label="Quick access"><ul>${links.map(link=>'<li>'+link+'</li>').join('')}</ul></nav>
<footer class="demo-bottom"><span role="status">${isAdmin?'Read-only · Fictional accounts':'Practice only · Sample costs and instant orders'}</span>${isAdmin?'':'<button class="secondary compact-button" data-reset>Reset demo</button>'}</footer>
</body></html>`;
  save(isAdmin?'admin/index.html':'index.html',html.replaceAll('assets/',assets).replaceAll('/static/object-',assets).replaceAll('.demo.webp','.webp'));
}
