// Static practice transport. Only the captured JSON and in-memory orders
// are available. The response headers, session and clock are local too.
(() => {
  const {home,admin,screens,fixtures,version}=window.practice;
  const actual=window.location;
  const dispatch=(path)=>window.dispatchEvent(new PopStateEvent('popstate',{state:history.state}));
  const external=url=>url.origin!==actual.origin;
  const route=()=>new URL((admin?home:'')+(actual.hash.startsWith('#/')?actual.hash.slice(1):admin?'':home),actual.origin);
  const known=p=>Object.hasOwn(screens,p)||Object.hasOwn(window.universusPages||{},p);
  const info=text=>{
    const bar=document.querySelector('#practice-bar span');
    if(bar){bar.textContent=text;bar.setAttribute('role','status')}
  };
  const unavailable=()=>info('This action requires a live account.');
  const jump=value=>{
    const url=new URL(value,route());
    if(external(url)||!known(url.pathname))return unavailable();
    history.pushState(null,'',url.href);
    dispatch();
  };
  window.practiceLocation=new Proxy({}, {get(_,key){
    if(['assign','replace'].includes(key))return jump;
    if(key==='reload')return ()=>actual.reload();
    if(key==='toString')return ()=>route().href;
    return route()[key];
  }});
  for(const key of ['pushState','replaceState']){
    const change=history[key].bind(history);
    history[key]=(state,title,next)=>{
      if(next==null)return change(state,title);
      const url=new URL(next,route());
      if(external(url))return;
      const hash=(admin?url.pathname.slice(home.length):url.pathname)+url.search;
      change(state,title,'#'+hash);
    };
  }
  const marker=document.querySelector('meta[name=session-mark]');
  if(marker)marker.content='decaf';
  window.practiceCookie='universus_session_mark=decaf; universus_session_ends='+Math.floor(Date.now()/1000+86400);
  for(const key of ['practiceLocal','practiceSession']){
    const map=new Map();
    window[key]={getItem:k=>map.get(k)??null,setItem:(k,v)=>map.set(k,String(v)),removeItem:k=>map.delete(k),clear:()=>map.clear(),key:i=>[...map.keys()][i],get length(){return map.size}};
  }
  window.PracticeSocket=class {
    static OPEN=1;
    constructor(){this.readyState=1;setTimeout(()=>this.onmessage?.({data:'{"type":"ready"}'}),50)}
    close(){this.readyState=3}
    send(){setTimeout(()=>this.onmessage?.({data:'{"type":"pong"}'}),5)}
  };
  const find=key=>fixtures[key]||fixtures[key.split('?')[0]]||fixtures[Object.keys(fixtures).find(k=>k.split('?')[0]===key.split('?')[0])];
  const lookup=key=>find(key)?.data;
  lookup.exact=key=>fixtures[key]?.data;
  const unavailableResult={success:false,error:{code:'PRACTICE_ONLY',message:'This action needs a live account.'}};
  window.fetch=async (input,init={})=>{
    const url=new URL(input.url||input,route());
    if(external(url))throw Error('Offline demo');
    if(init.signal?.aborted)throw init.signal.reason;
    const headers={'Content-Type':'application/json','x-site-version':version,Date:new Date().toUTCString()};
    const json=(data,status=200)=>new Response(JSON.stringify(data),{status,headers});
    const {pathname,search}=url;
    if(Object.hasOwn(screens,pathname))return new Response(screens[pathname],{headers:{'Content-Type':'text/html'}});
    if(pathname.endsWith('/alive')||pathname==='/ready')return new Response(null,{status:204,headers});
    const key=pathname.replace(/^\/(?:game-api|staff)\//,'/')+search;
    if((init.method||'GET')==='GET'){
      window.practiceSettle?.();
      const live = window.practiceRead?.(key,lookup);
      if(live!==undefined)return json({success:true,data:live});
      if(key.startsWith('/api/page-ads?'))return json({before:[],after:[],sidebar:[]});
      const entry=find(key);
      if(entry)return json(entry);
      if(key.startsWith('/api/auth/passkeys'))return json({success:true,data:{available:false,keys:[]}});
      if(key.startsWith('/api/auth/sessions'))return json({success:true,data:[]});
      console.debug('Unavailable fixture',key.split('?')[0]);
      window.practice.missing??=new Set();
      window.practice.missing.add(key.split('?')[0]);
      return json(unavailableResult,404);
    }
    if(key==='/api/users/me/interaction'||key.startsWith('/api/analytics/')||key.endsWith('/presence'))return json({success:true,data:{}});
    let body;
    try{body=JSON.parse(init.body||'{}')}catch{}
    const result=window.practiceAction?.(key,body,lookup);
    if(!result)unavailable();
    return result?json({...result,success:!result.error},result.error?409:200):json(unavailableResult,409);
  };
  document.querySelector('meta[name=server-time]')?.setAttribute('content',Date.now());
  document.addEventListener('submit',e=>e.preventDefault(),true);
  document.addEventListener('click',e=>{
    if(e.target.closest('[data-practice-reset],#logout-button')){
      e.preventDefault();e.stopImmediatePropagation();actual.reload();return;
    }
    const a=e.target.closest('a[href]');
    if(!a||a.hasAttribute('data-practice-switch'))return;
    if(external(a)||a.target==='_blank'||e.ctrlKey||e.metaKey){
      e.preventDefault();e.stopImmediatePropagation();unavailable();
    }
  },true);
  window.addEventListener('click',e=>{
    const a=e.target.closest?.('a[href]');
    if(!a||e.defaultPrevented||a.hasAttribute('data-practice-switch')||a.getAttribute('href').startsWith('#'))return;
    e.preventDefault();jump(a.href);
  });
  const notice=document.createElement('aside');
  notice.className='practice-notice';
  notice.textContent='This '+(admin?'admin':'player')+' demo is a sample with limited functionality. Some actions may fail as expected. Reloading resets your changes.';
  const dismiss=document.createElement('button');
  dismiss.type='button';
  dismiss.textContent='Dismiss';
  dismiss.addEventListener('click',()=>notice.remove());
  notice.append(dismiss);
  document.querySelector('main')?.prepend(notice);
  const indicator=document.querySelector('#link-state');
  if(indicator){
    const mark=document.createElement('a');
    mark.href='admin/';mark.dataset.practiceSwitch='';
    mark.className='practice-switch';mark.textContent='Demo';
    mark.title='Open the admin demo';
    indicator.after(mark);
    indicator.hidden=true;
  }
  // Production identity controls are visual examples only on Pages.
  const protect=node=>{
    if(node.nodeType!==1)return;
    const sensitive='input[type=password],input[autocomplete=one-time-code],input[autocomplete^=cc-]';
    const fields=node.matches(sensitive)?[node]:node.querySelectorAll(sensitive);
    for(const input of fields){
      input.disabled=true;
      input.autocomplete='off';
      input.placeholder='Unavailable in the demo';
    }
  };
  protect(document.body);
  new MutationObserver(records=>{
    for(const record of records)for(const child of record.addedNodes)protect(child);
  }).observe(document.body,{childList:true,subtree:true});
  const first=actual.hash;
  if(first.startsWith('#/')){
    history.replaceState(null,'',home);
    window.addEventListener('load',()=>setTimeout(()=>jump((admin?home:'')+first.slice(1)),200),{once:true});
  }
})();
