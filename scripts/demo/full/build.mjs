// Production documents and assets for Pages, sourced only from the isolated
// admin-configuration fixture. Raw responses remain in the temporary directory.
import {mkdirSync,writeFileSync,readFileSync,copyFileSync,readdirSync} from 'node:fs';
import {resolve,dirname,join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {adminPictures,adminShell} from './admin.mjs';
const read=name=>readFileSync(new URL(name,import.meta.url),'utf8');
const out=resolve(process.env.DEMO_OUT||'dist/full');
const project='/universus';
const mount=project+'/demo';
const raw=process.env.DEMO_RAW;
if(!raw)throw Error('Missing fixture directory');
const objects=fileURLToPath(new URL('../../../crates/app-web-frontend/static/objects/',import.meta.url));
function write(path,body){
  const filename=join(out,path);
  mkdirSync(dirname(filename),{recursive:true});
  writeFileSync(filename,body);
}
const policy="default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; font-src 'self'; connect-src 'none'; base-uri 'none'; form-action 'none'; frame-src 'none'; worker-src 'none'";
async function build(role){
  const admin=role==='admin', dir=admin?'/admin':'';
  const {pages,responses,files,origin,prefix}=JSON.parse(readFileSync(join(raw,role+'.json'),'utf8'));
  if(!/^http:\/\/(?:localhost|127\.0\.0\.1):[0-9]+$/.test(origin)||admin!==!!prefix)throw Error('Expected local test server');
  const virtual=admin?'/staff':'';
  const base=mount+dir;
  const remap=s=>admin?s.replaceAll(prefix+'/assets/',base+'/assets/').replaceAll(prefix,virtual)
    :s.replaceAll('/static/',mount+'/static/').replaceAll('/assets/planets/',mount+'/assets/planets/').replaceAll('/look/',mount+'/look/');
  const assets=new Set();
  if(admin)for(const file of adminPictures())assets.add('/assets/'+file);
  function scan(s){
    for(const [path] of s.matchAll(/\/(?:static|assets(?:\/planets)?)\/[\w.-]+\.(?:js|css|svg|webp|woff2|png)\b/g)){
      if(!path.includes('object-')&&(!admin||path.startsWith('/assets/'))) assets.add(path);
    }
  }
  for(const name of files){
    const path=name.slice(prefix.length);
    if(!path.includes('object-')&&!path.includes('public.'))scan(path);
  }
  const route=admin?prefix:'/overview';
  const start=pages[route];
  if(!start||Object.keys(pages).length<(admin?30:40))throw Error('Missing signed-in pages');
  const version='demo';
  function clean(s){
    return remap(s).replaceAll(origin,'').replace(/https?:\/\/(?:localhost|127\.0\.0\.1):\d+/g,'')
      .replace(/(<meta name="(?:session-mark|mcp-relay|service-worker)" content=")[^"]*/g,'$1')
      .replace(/(<meta name="site-version" content=")[^"]*/g,'$1'+version)
      .replace(/<link rel="manifest"[^>]+>/g,'')
      .replace(/<template id="first-answers">[\s\S]*?<\/template>/g,'');
  }
  const screens={};
  for(const [path,page] of Object.entries(pages)){
    scan(page);
    let html=clean(page);
    if(admin)html=adminShell({html}).html;
    else html=html.replace('id="logout-button">Log out','data-practice-reset>Reset demo')
      .replace('<a href="/players">My profile</a>','<a href="/players">My profile</a></li><li><a href="admin/" data-practice-switch>Admin demo</a>');
    screens[virtual+path.slice(prefix.length)]=html;
  }
  const fixtures={};
  for(const [path,value] of Object.entries(responses)){
    const key=path.slice((prefix||'/game-api').length);
    if(!admin && /^\/api\/funding(?:[/?]|$)/.test(key))continue;
    if(!key.startsWith('/api/')||key.startsWith('/api/auth/')&&admin||key==='/api/admin/session')continue;
    const json=JSON.stringify(value,(k,v)=>typeof v!=='boolean'&&/^(?:sessionId|token|accessToken|refreshToken|password|secret|sessionToken|apiKey|csrfToken|privateKey|totpSecret|recoveryCode)$/i.test(k)?null:v);
    scan(json);
    fixtures[key]=JSON.parse(clean(json));
  }
  // Public practice must never contain a live donation link, portal or billing state,
  // even when rebuilding from an older capture with funding enabled.
  if(!admin)fixtures['/api/funding']={success:true,data:{
    settings:{profile:'standard',title:'',message:'',links:[],membershipMode:'off',donationEnabled:false,
      monthlyEnabled:false,allowCustom:false,top:false,bottom:false,overview:false},
    now:0,memberActive:false,memberUntil:null,accessRequired:false,donationActive:false,
    stripeAvailable:false,membershipPortal:false,donationPortal:false,prices:[],currency:null,currencyInherited:true
  }};
  // The practice lobby never signs up real players or switches credentials.
  if(!admin)fixtures['/api/lobby']??={success:true,data:{preferredUniverseId:null,terms:{},worlds:[
    {universeId:1,name:'Aurora',speed:1,playerCount:893,home:true,current:true,joined:true,username:'Vela',state:'online'},
    {universeId:2,name:'Meridian',speed:2,playerCount:0,registrationOpen:false,state:'online'}
  ]}};
  const documents=admin?screens:Object.fromEntries(Object.entries(screens).filter(([path])=>/^\/(help|terms|impressum|returns|privacy-policy)/.test(path)));
  const pack=JSON.stringify({fixtures,screens:documents,home:virtual||'/overview',admin,version});
  if(/eyJ[\w-]{10,}\.[\w-]{8,}\.[\w-]{15,}|BEGIN .*PRIVATE KEY|Bearer [\w.-]+|Str0ng-Commander-Password|localhost:\d+|127\.0\.0\.1:\d+/i.test(pack)||prefix&&pack.includes(prefix))throw Error('Unsafe fixture data');
  write(dir+'/practice.js',`window.practice=${pack};\n${read('runtime.js')}\n${admin?'':read('player-actions.js')}`);
  const title=admin?'Admin':'Player';
  const jump=admin?'../':'admin/';
  const banner=`<div id="practice-bar"><b>${title} demo</b><span>Sample only · Some actions may fail · Changes reset on reload</span><a data-practice-switch href="${jump}">${admin?'Player':'Admin'} demo</a><a data-practice-switch href="${project}/">Documentation</a><button type="button" data-practice-reset>Reset</button></div>`;
  write(dir+'/index.html',screens[virtual||'/overview'].replace('<head>',`<head><meta http-equiv="Content-Security-Policy" content="${policy}"><script src="practice.js" defer></script><link rel="stylesheet" href="practice.css">`).replace('</body>',banner+'</body>'));
  write(dir+'/practice.css',read('practice.css'));
  if(!admin){
    for(const skin of ['game','page'])write('/look/'+skin+'.css','/* Default game theme */');
    const digest=files.join(' ').match(/object-[\w-]+\.([a-f0-9]+)\.webp/)[1];
    mkdirSync(join(out,'static'),{recursive:true});
    for(const f of readdirSync(objects))if(f.endsWith('.webp')){
      const name=f.replace(/-1x\.webp$/,'.webp').slice(0,-5);
      copyFileSync(join(objects,f),join(out,'static','object-'+name+'.'+digest+'.webp'));
    }
  }
  const done=new Set();
  async function asset(path){
    done.add(path);
    const r=await fetch(origin+prefix+path,{redirect:'error'});
    if(!r.ok)throw Error('Missing asset '+path+' '+r.status);
    let body=Buffer.from(await r.arrayBuffer());
    if(/\.(css|js)$/.test(path)){
      let s=body.toString();
      if(path.endsWith('.css'))scan(s);
      if(admin&&path==='/assets/site.js')s=adminShell({script:s}).script;
      s=remap(s);
      if(path.endsWith('.js')){
        s=s.replaceAll('window.location.','window.practiceLocation.').replace(/(?<![.\w])location\./g,'practiceLocation.')
          .replaceAll('navigator.serviceWorker','navigator.practiceWorker').replaceAll('const { serviceWorker } = window.navigator;', 'const serviceWorker = null;')
          .replaceAll('new WebSocket(', 'new PracticeSocket(').replaceAll('WebSocket.OPEN','PracticeSocket.OPEN')
          .replaceAll('document.cookie','window.practiceCookie')
          .replaceAll('localStorage','practiceLocal').replaceAll('sessionStorage','practiceSession')
          .replaceAll('BroadcastChannel','PracticeChannel')
          .replace('return /^\\/(assets|static)\\/','return /^'+mount.replaceAll('/','\\/')+'\\/(assets|static)\\/');
      }
      body=s;
    }
    write(dir+path,body);
  }
  while(done.size<assets.size)await Promise.all([...assets].filter(p=>!done.has(p)).slice(0,8).map(asset));
  console.log(role,Object.keys(screens).length,'routes',Object.keys(fixtures).length,'responses',done.size,'static files');
}
await build('admin');
await build('player');
