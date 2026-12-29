import { withFonts } from '../browser-fonts.mjs';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens', 'base', 'components', 'shell', 'shop_art', 'social'].map(name => read('src/styles/' + name + '.css')).join('\n'));
const scripts = ['mentions', 'chat_actions', 'chat_history', 'chat_trade', 'chat']
  .map(name => read('src/client/social/' + name + '.js').split('  // One shell per document.')[0]).join('\n');
const words = Object.assign({}, ...['social', 'gameplay', 'shell', 'commerce'].map(area => JSON.parse(read('locales/en-US/' + area + '.json'))));
const shared = read('src/client/social/shared.js');
const allianceFields = ['fieldHtml', 'choiceHtml'].map(name => {
  const start = shared.indexOf('  function ' + name + '(');
  return shared.slice(start, shared.indexOf('\n  }', start) + 4);
}).join('\n');

test('drag the folded toggle and caption, restore across resizes and reset from keyboard', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(1300, 900);
  const chat = read('src/client/social/chat.js');
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div id="content"></div><div class="notices" id="notices"></div>';
    const $ = (s, r = document) => r.querySelector(s), t = String, escapeHtml = String, icon = () => '', tipText = () => '';
    const meta = () => '', signedOut = false, realtime = { on(f) { window.live = f; return () => {}; } }, loadChat = () => {}, formatNumber = String;
    const jsonBody = JSON.stringify;
    const captureApi = async (path, req) => {
      if (!req) return {ok:true,value:path.endsWith('channels') ? [{kind:'global',id:53},{kind:'trade',id:51}] : {id: 42}};
      const data = JSON.parse(req.body);
      if (data.chatDock) window.saved = data.chatDock;
      if ('chatDockWidth' in data) window.dimensions = [data.chatDockWidth, data.chatDockHeight];
      return {ok:true}; };
    ${chat.slice(chat.indexOf('  const chatUnread ='), chat.indexOf('  async function loadChat'))}
    ${chat.slice(chat.indexOf('  const floatingChat ='))}
    window.incoming = (id, authorId, channelId = 53) => live({data:{eventType:'chat.line',payload:{id,authorId,channelId}}});
    window.fallback = chatUnread => floatingChat.apply({chatAllowed:true,floatingChat:false,chatUnread});
    window.restore = (point, [chatDockWidth, chatDockHeight] = [0,0]) => floatingChat.apply({
      chatAllowed:true, floatingChat:true, chatUnread:true, chatPosition:'right',chatDock:point,chatDockWidth,chatDockHeight
    });
    window.sizeOf = () => [$('.chat-popup').offsetWidth, $('.chat-popup').offsetHeight];
    window.bubbleTop = () => $('.chat-bubble').getBoundingClientRect().top;
    window.toast = (kind = '') => {
      document.documentElement.style.setProperty('--notice-room', '150px');
      $('#notices').innerHTML = '<div class="notice ' + kind + '" style="height:120px">Saved</div>';
    };
    window.corner = () => { const r = $('[data-resize-chat]').getBoundingClientRect(); return {x:r.x+10,y:r.y+10}; };
    restore(null);
  })()`);
  const drag = async (selector, x, y) => {
    const point = await page.js(`(() => {const r=document.querySelector('${selector}').getBoundingClientRect();return {x:r.left+r.width/2,y:r.top+r.height/2};})()`);
    const mouse = (type, where) => page.cdp('Input.dispatchMouseEvent', {type, ...where, button:'left', buttons:type === 'mouseReleased' ? 0 : 1, clickCount:1});
    await mouse('mousePressed', point);
    await mouse('mouseMoved', {x,y});
    await mouse('mouseReleased', {x,y});
  };
  const home = await page.js('bubbleTop()');
  await page.js('toast("danger")');
  assert.equal(await page.js('bubbleTop()'), home, 'centered notice does not move a right-side bubble');
  await page.js('toast()');
  const clear = 'document.querySelector(".chat-bubble").getBoundingClientRect().bottom < document.querySelector("#notices").getBoundingClientRect().top';
  assert(await page.until(clear));
  await page.js('document.querySelector("#notices").classList.add("is-high")');
  assert.equal(await page.js('bubbleTop()'), home, 'notice moved to the top');
  await page.js('document.querySelector("#notices").classList.remove("is-high"), restore([0,1000])');
  assert.equal(await page.js('bubbleTop()'), home, 'opposite side stays still');
  await page.js('restore([1000,400])');
  const middle = await page.js('bubbleTop()');
  await page.js('document.querySelector("#notices").replaceChildren(), document.documentElement.style.removeProperty("--notice-room")');
  assert.equal(await page.js('bubbleTop()'), middle, 'custom position above a notice stays still');
  await page.js('restore(null), toast()');
  assert(await page.until(clear));
  await page.js('document.querySelector("#notices").replaceChildren()');
  assert.equal(await page.js('bubbleTop()'), home, 'reserved page space can remain after dismissal');
  assert(await page.js('window.saved === undefined'));
  await page.js('document.documentElement.style.removeProperty("--notice-room"), incoming(9,42)');
  const bubble = 'document.querySelector(".chat-bubble [data-new]")';
  assert.equal(await page.js(bubble + '.hidden'), true);
  await page.js('Promise.all([incoming(10,11), incoming(10,11), incoming(11,11), incoming(12,21,51)])');
  assert.equal(await page.js(bubble + '.firstChild.nodeValue'), '2');
  await page.js('live({data:{eventType:"chat.deleted",payload:{lineId:10}}})');
  assert.equal(await page.js(bubble + '.firstChild.nodeValue'), '1');
  await drag('.chat-bubble', 100, 200);
  assert(await page.until('window.saved?.[0] < 200'));
  assert.equal(await page.js('document.querySelector(".chat-popup").hidden'), true);
  await page.click('.chat-bubble');
  assert(await page.js(`!!document.querySelector('.chat-caption a[href="/chat"][aria-label] svg') && !document.querySelector('.chat-caption a').textContent.trim()`));
  await drag('#chat-caption', 1200, 780);
  assert(await page.until('window.saved?.[0] > 800'));
  const initial = await page.js('sizeOf()');
  const corner = await page.js('corner()');
  await drag('[data-resize-chat]', corner.x - 100, corner.y - 65);
  assert(await page.until('window.dimensions?.[0] > ' + initial[0] + ' && dimensions[1] > ' + initial[1]));
  const resized = await page.js('dimensions');
  assert.deepEqual(await page.js('sizeOf()'), resized);
  await page.click('[data-fold]');
  await page.js('restore(saved, dimensions)');
  await page.click('.chat-bubble');
  assert.deepEqual(await page.js('sizeOf()'), resized);
  await page.size(320, 620);
  const fits = '(() => {const r=document.querySelector(".chat-popup").getBoundingClientRect();return r.left>=0 && r.right<=innerWidth && r.top>=0 && r.bottom<=innerHeight;})()';
  assert(await page.until(fits));
  await page.size(1300, 900);
  assert.deepEqual(await page.js('sizeOf()'), resized);
  await page.js('document.querySelector("[data-resize-chat]").focus()');
  await page.key('ArrowRight');
  await page.key('ArrowUp');
  assert(await page.until('dimensions[0] === ' + (resized[0]+24) + ' && dimensions[1] === ' + (resized[1]+24)));
  await page.key('Home');
  assert(await page.until('dimensions[0] === 0 && dimensions[1] === 0'));
  assert.deepEqual(await page.js('sizeOf()'), initial);
  await page.cdp('Emulation.setTouchEmulationEnabled', {enabled:true});
  const tip = await page.js('corner()');
  const touch = (type, where) => page.cdp('Input.dispatchTouchEvent', {type, touchPoints: where ? [where] : []});
  await touch('touchStart', tip);
  await touch('touchMove', {x:tip.x+65,y:tip.y+40});
  await touch('touchEnd');
  assert(await page.until('dimensions[0] >= 240 && dimensions[0] < ' + initial[0]));
  assert(await page.until(fits));
  await page.cdp('Emulation.setTouchEmulationEnabled', {enabled:false});
  await page.click('[data-resize-chat]');
  assert(await page.until('dimensions[0] === 0 && dimensions[1] === 0'));
  await page.size(320,620);
  await page.js('document.querySelector("#chat-caption").focus()');
  await page.key('Home');
  assert(await page.until('saved[0] === 1000 && saved[1] === 1000'));
  await page.key('ArrowLeft');
  assert(await page.until('saved[0] === 950'));
  await page.js(`document.body.insertAdjacentHTML('beforeend','<a class="nav-link" href="/chat">Chat</a>'),fallback(true)`);
  const menu = 'document.querySelector(".nav-link .nav-unread")';
  assert.equal(await page.js(menu + '.dataset.count'), '1');
  await page.js('Promise.all([incoming(15,42),incoming(16,11),incoming(16,11),incoming(17,21,51)])');
  assert.equal(await page.js(menu + '.dataset.count'), '2');
  await page.js("document.dispatchEvent(new CustomEvent('playerblockchange',{detail:{playerId:11,scope:'chat'}}))");
  assert(await page.js(menu + '.hidden'));
  await page.js('fallback(false)');
  assert.equal(await page.js(menu), null);
  assert.deepEqual(page.errors, []);
});

test('public replies, private replies, reports, staff labels, trade shortcuts, member-only alliance requests and global reactions', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 720);
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div id="root"></div>';
    const texts = ${JSON.stringify(words)}, t = (k, v = {}) => (texts[k] || k).replace(/\\{(\\w+)\\}/g, (_, key) => v[key]);
    const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
    const escapeHtml = s => String(s).replaceAll('<', '&lt;'), icon = n => '<i class="icon" data-symbol="' + n + '"></i>', tipText = text => ' data-tip="' + escapeHtml(text) + '"';
    const playerName = n => '<bdi>' + escapeHtml(n) + '</bdi>', named = t, id = String, shortOf = () => '12:00', numeric = Number;
    const formatNumber = String, query = () => new URLSearchParams(), serverNow = Date.now, unixOf = value => Number(value) || Date.parse(value) / 1000;
    const loading = () => {}, finish = () => {}, failure = (_, e) => { throw e; }, refuse = () => {}, feedback = () => {};
    const floatingChat = { ready() {}, follows: () => true }, wireTabs = (tabs, fn) => tabs.onclick = e => fn(e.target);
    const orderKeys = () => ({sign: a => a, done() {}}), realtime = { on: f => { window.pushLine = f; return () => {}; } };
    const TRADE_GOODS = ['metal','crystal','deuterium'], RESOURCE_LABELS = Object.fromEntries(TRADE_GOODS.map(k => [k, () => k]));
    const one = { id: 8, avatar: 'catpilot-avatar', author: 'Mira', authorId: 7, text: '<img> Scout [2:177:6] [universe:3] [U:0] [2:1:4:5]', staffBadge: 'moderator', sentAt: Date.now()/1000 };
    const channels = [{id:1,kind:'global'}, {id:2,kind:'trade'}, {id:3,kind:'alliance'}, {id:4,kind:'help',helpBotMaxChars:50}];
    const universe = {id:3,name:'Lyra <img>',speed:4,playerCount:23};
    const openDialog = dialog => dialog.showModal();
    const api = async path => path === '/api/universe' ? [universe] : path === '/api/universe/3' ? universe : path.endsWith('channels') ? channels : path.endsWith('/me') ? {id: 42, username:'Joe'} : { lines:path.includes('/channels/2/') ? [one, {...one,id:11,text:'A'.repeat(650)}, {...one,id:12,replyToId:8,text:'test'}, {...one,id:13,avatar:null,staffBadge:'admin',author:'A'.repeat(32), text:'test'}] : [one], hasMore:false };
    ${read('src/client/commerce/shared.js').split('  const shopLine =')[0]}
    const badgeName = badge => badge.name, badgePicture = () => '<i class="goal-picture"></i>';
    const custom = { avatar:'solar-avatar', badges:[{name:'Admiral'}],rank:16,allianceTag:'A<bc>' };
    window.searched = [];
    const captureApi = async path => {
      if (path.includes('/mentions?')) {
        searched.push(path);
        if (path.endsWith('jo')) return new Promise(resolve => window.slow = () => resolve({ok:true,value:[{id:11,username:'Johan'}]}));
        return {ok:true,value:[{...custom,id:12,username:'Cori'},{id:42,username:'Joe'}]};
      }
      if (path.endsWith('/profile')) return {ok:true,value:{...custom,username:'Mira',ranks:{total:16},scores:{total:123}}};
      return {ok:true,value:channels.slice()};
    }, withButtonLock = (_, f) => f(), openReport = data => window.report = data.address;
    window.kick = () => { channels.splice(2, 1); return loadChat($('#root')); };
    document.documentElement.lang = 'en-US';
    window.sent = [];
    const send = async (path, body) => {
      if (path.endsWith('/edit') || path.endsWith('/delete')) {
        window.lastChange = {path,body};
        return {channelId:1,lineId:9,...body,editedAt:new Date().toISOString()};
      }
      sent.push({path,body});
      if (path.endsWith('/helpbot')) return window.botAnswer;
      if (path.endsWith('reactions')) return {lineId:8,reactions:{clap:1},myReactions:['clap']};
      return {line:{...one, id:9, author:'Joe', avatar:'fortress-avatar', authorId:42, staffBadge:null, ...body}};
    };
    ${allianceFields}
    const place = () => '[2:177:6]', planet = {id:11}, chosenPlanet = async () => ({planet,planets:[planet]});
    const goodsOptions = () => TRADE_GOODS.map(key => [key, key]);
    const planetChoice = () => '<select name="from"><option value="11">Orion</option></select>';
    const galaxyLink = at => '<a href="/galaxy?at='+at.galaxy+':'+at.system+':'+at.position+'">'+place()+'</a>';
    const amountOf = ({resource,amount}) => amount + ' ' + resource;
    const formDialog = ({task,fields,opened,danger}) => {
      if (fields.includes('edit-line') || danger) {
        window.lastField = fields;
        return task({message:{value:window.newText}}).catch(error => window.changeError = error.message);
      }
      if (fields.includes('trade-link')) return task({token:{value:'[universe:3]'}});
      if (!fields.includes('aid-type')) return task({subject:{value:'About chat'},body:{value:'Private answer'}});
      const box = document.createElement('dialog');
      box.innerHTML = '<form>' + fields + '<button type="submit">Insert</button></form>';
      document.body.append(box);
      const form = $('form', box);
      opened(form);
      form.onsubmit = event => { event.preventDefault(); task(form.elements); box.remove(); };
      box.showModal();
    };
    ${scripts}
    await loadChat($('#root'));
    window.hit = selector => $(selector).click();
  })()`);
  const hit = selector => page.js('hit(' + JSON.stringify(selector) + ')');
  assert.equal(await page.js('document.documentElement.scrollWidth'), 320);
  assert.deepEqual(await page.js('Array.from(document.querySelectorAll(".chat-kind i"), i => i.dataset.symbol)'), ['galaxy','swap','alliance','help']);
  assert.equal(await page.js('document.querySelector(".chat-role").textContent'), 'Moderator');
  assert.equal(await page.js('document.querySelector("[data-chat-body] a").getAttribute("href")'), '/galaxy?at=2:177:6');
  assert.equal(await page.js('document.querySelectorAll("[data-chat-universe]").length'), 1);
  await hit('[data-chat-universe]');
  assert(await page.until('!!document.querySelector("#chat-universe-title")'));
  assert.equal(await page.js('document.querySelector("dialog img")'), null);
  await page.js('document.querySelector("dialog").close()');
  await hit('.chat-reference');
  assert(await page.until('document.querySelector("#chat-text").value.trim() === "[universe:3]"'));
  await page.js('document.querySelector("#chat-text").value = ""');
  const portraitVisible = selector => page.js(`(() => {
    const rect = document.querySelector(${JSON.stringify(selector + ' .chat-initial .shop-art')})?.getBoundingClientRect();
    return !!rect && rect.width >= 24 && Math.abs(rect.width - rect.height) < 1;
  })()`);
  const actionsFit = () => page.js(`Array.from(document.querySelectorAll('.line-tools')).every(tools => {
    const row = tools.closest('[data-line]').getBoundingClientRect();
    if (getComputedStyle(tools).position !== 'absolute') return false;
    const top = tools.getBoundingClientRect().top;
    return [...tools.children].every(button => {
      const r = button.getBoundingClientRect();
      return r.width >= 24 && r.left >= row.left && r.right <= row.right + 1 &&
        Math.abs(r.top - top) <= 2;
    });
  })`);
  assert(await portraitVisible('[data-line="8"]'));
  assert(await actionsFit());
  assert.equal(await page.js('document.querySelectorAll(".chat-log img").length'), 0);
  await hit('#channel-2');
  await page.js('[[8,7],[20,42],[21,7],[22,7],[21,7]].forEach(([id,authorId]) => pushLine({data:{eventType:"chat.line",payload:{id,authorId,channelId:1}}}))');
  const global = 'document.querySelector("#channel-1 [data-new]")';
  assert.equal(await page.js(global + '.firstChild.nodeValue'), '2');
  await hit('#channel-1');
  assert(await page.until(global + '.hidden'));
  const lineSize = () => page.js(`[document.querySelector('[data-line]').offsetHeight, document.querySelector('.chat-scroll').scrollHeight]`);
  for (const width of [320, 1200]) {
    await page.size(width, 720);
    await page.js(`document.querySelector('#root').style.cssText = ${JSON.stringify(width === 320 ? '' : 'position:fixed;right:4px;bottom:4px;width:365px;transform:translateZ(0);overflow:hidden')}`);
    await page.js('document.querySelector("[data-reaction-picker]").focus({ preventScroll: true })');
    await page.js('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
    const before = await lineSize();
    await page.key('Enter');
    assert.equal(await page.js('document.activeElement.dataset.react || document.activeElement.outerHTML.slice(0,200)'), 'thumbs_up');
    assert.deepEqual(await lineSize(), before);
    assert(await page.js(`(() => {
      const box = document.querySelector('.reaction-options').getBoundingClientRect();
      const anchor = document.querySelector('[data-reaction-picker]').getBoundingClientRect();
      const choices = Array.from(document.querySelectorAll('.reaction-options button'));
      return box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight &&
        Math.min(Math.abs(box.bottom - anchor.top), Math.abs(box.top - anchor.bottom)) <= 7 &&
        choices.length === 6 && choices.every(choice => {
          const r = choice.getBoundingClientRect();
          return r.width >= 36 && r.top === choices[0].getBoundingClientRect().top &&
            choice.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
        });
    })()`));
    await page.key('ArrowLeft');
    assert.equal(await page.js('document.activeElement.dataset.react'), 'cry');
    await page.key('Escape');
    assert(await page.js(`document.activeElement.matches('[data-reaction-picker][aria-expanded="false"]') && !document.querySelector('.reaction-options')`));
  }
  await page.js('document.querySelector("#root").removeAttribute("style")');
  await page.size(320, 720);
  await hit('[data-reaction-picker]');
  await page.click('[data-react="clap"]');
  assert.equal(await page.js(`document.querySelector('[data-react="clap"]').getAttribute('aria-pressed')`), 'true');
  await hit('.chat-meta [data-chat-player="7"]');
  assert(await page.until('!!document.querySelector(".chat-card .mention-medal")'));
  assert.match(await page.js('document.querySelector(".chat-card").textContent'), /16.*Admiral/s);
  await page.key('Escape');
  await page.js(`window.draft = value => { const input = document.querySelector('#chat-text'); input.focus(); input.value = value; input.dispatchEvent(new Event('input')); }`);
  await page.js('draft("private words @jo")');
  assert(await page.until('window.slow !== undefined'));
  await page.js('draft("private words @co")');
  assert(await page.until('!!document.querySelector(".chat-suggestions .shop-art")'));
  await page.js('slow()');
  assert.deepEqual(await page.js('searched'), ['/api/chat/mentions?prefix=jo','/api/chat/mentions?prefix=co']);
  assert.equal(await page.js('document.querySelectorAll(".chat-suggestions li").length'), 1);
  assert.match(await page.js('document.querySelector(".chat-suggestions").textContent'), /@Cori.*16.*Admiral/s);
  await page.key('ArrowDown');
  await page.key('Enter');
  assert.equal(await page.js('document.querySelector("#chat-text").value'), 'private words @Cori ');
  assert.equal(await page.js('sent.length'), 1);
  await page.js('draft("")');
  const lineGeometry = () => page.js(`(() => {
    const row = document.querySelector('.chat-line');
    const scroll = row.closest('.chat-scroll');
    return [row.offsetHeight, row.getBoundingClientRect().top, scroll.scrollHeight, scroll.scrollTop];
  })()`);
  const beforeMenu = await lineGeometry();
  const toolsVisible = () => page.js('getComputedStyle(document.querySelector(".line-tools")).opacity === "1"');
  const moveAway = () => page.cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 });
  const point = await page.js(`(() => {
    const row = document.querySelector('.chat-line');
    row.scrollIntoView({block:'center'});
    const box = row.querySelector('.chat-initial').getBoundingClientRect();
    return { x: box.left + box.width/2, y: box.top + box.height/2 };
  })()`);
  const hover = () => page.cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', ...point });
  await moveAway();
  assert.equal(await toolsVisible(), false);
  await hover();
  assert(await page.until('document.querySelector(".chat-card:not([hidden]) a")?.getAttribute("href") === "/players?id=7"'));
  assert(await page.js('!!document.querySelector(".chat-card [data-mention-player]")'));
  assert(await toolsVisible());
  assert.deepEqual(await lineGeometry(), beforeMenu);
  await moveAway();
  assert(await page.until('document.querySelector(".chat-card").hidden'));
  assert.equal(await toolsVisible(), false);
  await page.js('document.querySelector("button.chat-initial").focus()');
  assert(await page.until('document.activeElement.getAttribute("aria-expanded") === "true" && !document.querySelector(".chat-card").hidden'));
  await page.key('Escape');
  assert(await page.js('document.activeElement.matches(".chat-initial") && document.querySelector(".chat-card").hidden'));
  await page.cdp('Emulation.setTouchEmulationEnabled', { enabled: true });
  await page.cdp('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [point] });
  await page.cdp('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  assert(await page.until('document.activeElement.matches(".chat-card a")', 1500));
  await page.key('Escape');
  const bodyPoint = await page.js(`(() => {
    const box = document.querySelector('[data-chat-body]').getBoundingClientRect();
    return { x: box.left + 4, y: box.top + 6 };
  })()`);
  await page.cdp('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [bodyPoint] });
  await page.cdp('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  assert(await page.until('document.activeElement.matches(".chat-line")', 1500));
  assert(await toolsVisible());
  assert.deepEqual(await lineGeometry(), beforeMenu);
  await page.cdp('Emulation.setTouchEmulationEnabled', { enabled: false });
  await moveAway();
  assert(await page.tabTo('[data-chat-reply]', 5));
  assert(await toolsVisible());
  await page.key('Escape');
  assert.equal(await toolsVisible(), false);
  await hover();
  await page.click('[data-chat-more]');
  assert.equal(await page.js('document.activeElement.hasAttribute("data-block-author")'), true);
  assert.deepEqual(await lineGeometry(), beforeMenu);
  assert(await page.js(`(() => {
    const panel = document.querySelector('.chat-extra:popover-open');
    const box = panel.getBoundingClientRect();
    const trigger = document.querySelector('[data-chat-more]').getBoundingClientRect();
    return box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight &&
      (box.top >= trigger.bottom || box.bottom <= trigger.top) && panel.scrollWidth <= panel.clientWidth;
  })()`));
  await page.key('Escape');
  assert.equal(await page.js('document.activeElement.hasAttribute("data-chat-more") && document.querySelector(".chat-extra").hidden'), true);
  assert.deepEqual(await lineGeometry(), beforeMenu);
  await page.click('[data-chat-more]');
  await page.click('#chat-text');
  assert(await page.js('document.querySelector(".chat-extra").hidden && document.querySelector("[data-chat-more]").getAttribute("aria-expanded") === "false"'));
  assert.equal(await page.js('document.querySelectorAll(".line-tools :is([data-chat-private],[data-report-line])").length'), 2);
  await hover();
  assert(await page.js(`(() => {
    const report = document.querySelector('[data-report-line]');
    return report.ariaLabel === report.dataset.tip && !!report.ariaLabel && !!report.querySelector('[data-symbol=flag]');
  })()`));
  await page.click('[data-report-line]');
  assert.equal(await page.js('window.report'), '/api/chat/lines/8/report');
  await page.click('[data-chat-private]');
  await hit('[data-chat-reply]');
  await page.js('document.querySelector("#chat-text").value = "Public answer"');
  await hit('#chat-form [type="submit"]');
  assert.deepEqual(await page.js('window.sent'), [
    {path:'/api/chat/lines/8/reactions',body:{reaction:'clap',active:true}},
    {path:'/api/messages/send',body:{to:'Mira',toUserId:7,subject:'About chat',body:'Private answer'}},
    {path:'/api/chat/channels/1/lines',body:{text:'Public answer',replyToId:8}}
  ]);
  assert.match(await page.js('document.querySelector("[data-quote]").textContent'), /Mira/);
  assert(await portraitVisible('.chat-line.is-mine'));
  assert(await actionsFit());
  assert.equal(await page.js('document.querySelectorAll("[data-edit-line]").length'), 1);
  const ownMenu = () => hit('.is-mine [data-chat-more]');
  await page.js('window.newText = "@helpbot private question"');
  await ownMenu();
  await hit('[data-edit-line]');
  assert.match(await page.js('window.changeError'), /HelpBot is unavailable/);
  assert.equal(await page.js('!!window.lastChange'), false);
  await page.js('window.newText = "Updated <img>"');
  await ownMenu();
  await hit('[data-edit-line]');
  assert.match(await page.js('window.lastField'), /Public answer/);
  assert.deepEqual(await page.js('window.lastChange'), {path:'/api/chat/lines/9/edit',body:{text:'Updated <img>'}});
  assert.equal(await page.js('document.querySelector(".is-mine [data-chat-body]").textContent'), 'Updated <img>');
  assert.equal(await page.js('document.querySelectorAll(".is-mine [data-chat-body] img").length'), 0);
  assert.equal(await page.js('document.querySelectorAll(".is-mine [data-edited]").length'), 1);
  await page.js('(() => { for (const [text,delta] of [["New quote",2],["Stale",1]]) pushLine({data:{eventType:"chat.edited",payload:{channelId:1,lineId:8,text,editedAt:new Date(Date.now()+delta*1000).toISOString()}}}) })()');
  assert.match(await page.js('document.querySelector("[data-quote]").textContent'), /New quote/);
  assert.equal(await page.js('document.querySelectorAll("[data-line] [data-edited]").length'), 2);
  await page.js('pushLine({data:{eventType:"chat.deleted",payload:{channelId:1,lineId:8}}})');
  assert.doesNotMatch(await page.js('document.querySelector(".chat-log").textContent'), /New quote/);
  await ownMenu();
  await hit('[data-delete-line]');
  assert.deepEqual(await page.js('window.lastChange'), {path:'/api/chat/lines/9/delete',body:{}});
  assert.equal(await page.js('document.querySelectorAll(".is-mine").length'), 0);
  assert.doesNotMatch(await page.js('document.querySelector(".chat-log").textContent'), /Scout/);
  await hit('[data-channel="2"]');
  await hit('[data-trade="crystal"]');
  assert.equal(await page.js('document.querySelector("#chat-text").value.trim()'), '[crystal]');
  assert.equal(await page.js('document.querySelectorAll("[data-reaction-picker]").length'), 0);
  assert.equal(await page.js('document.documentElement.scrollWidth'), 320);
  assert.equal(await page.js('document.querySelectorAll("[data-continued]").length'), 1);
  assert.equal(await page.js('document.querySelector("[data-continued]").dataset.line'), '11');
  assert.equal(await page.js(`document.querySelector('[data-line="13"] .chat-initial').textContent`), 'A');
  const fits = () => page.js('Array.from(document.querySelectorAll(".chat-scroll, .chat-line")).every(n => n.scrollWidth <= n.clientWidth + 1)');
  assert.equal(await fits(), true);
  await page.js('document.querySelector("#root").classList.add("chat-compact")');
  const inlineTabs = () => page.js(`[...document.querySelectorAll('.chat .tab')].every(tab => {
    const icon = tab.querySelector('.chat-kind').getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(tab.querySelector('.chat-kind').nextSibling);
    const label = range.getBoundingClientRect();
    return icon.width > 0 && icon.right <= label.left && Math.abs(icon.top + icon.height/2 - label.top - label.height/2) < 3 &&
      range.getClientRects().length === 1 && tab.scrollWidth <= tab.clientWidth + 1;
  })`);
  assert(await inlineTabs());
  assert.equal(await page.js('document.documentElement.scrollWidth'), 320);
  assert.equal(await fits(), true);
  assert(await actionsFit());
  assert(await portraitVisible('[data-line="8"]'));
  await page.size(1100, 800);
  assert(await inlineTabs());
  assert(await portraitVisible('[data-line="8"]'));
  assert(await actionsFit());
  await page.js('document.querySelector("#root").classList.remove("chat-compact")');
  assert.equal(await fits(), true);
  assert.equal(await page.js('getComputedStyle(document.querySelector("[data-continued] .chat-identity")).display'), 'none');
  assert.equal(await page.js('document.querySelector(".chat-alliance-bar").hidden'), true);
  await hit('[data-channel="3"]');
  assert.equal(await page.js('document.querySelector(".chat-alliance-bar").hidden'), false);
  await page.size(320, 720);
  await page.js('document.querySelector("#root").classList.add("chat-compact")');
  assert.equal(await page.js('document.documentElement.scrollWidth'), 320);
  await page.js('document.querySelector("#chat-text").value = "before 20 UTC <img>"');
  await page.click('[data-alliance-request]');
  assert.equal(await page.js('document.querySelector("#aid-count").disabled'), true);
  await page.js(`(() => { const cmd = document.querySelector('#aid-type'); cmd.value = 'resources'; cmd.dispatchEvent(new Event('change'));
    document.querySelector('#aid-count').value = '1200'; document.querySelector('#aid-good').value = 'crystal'; })()`);
  await hit('dialog [type="submit"]');
  const draft = '/resources [2:177:6] [crystal:1200] before 20 UTC <img>';
  assert.equal(await page.js('document.querySelector("#chat-text").value'), draft);
  assert.equal(await page.js('sent.length'), 3);
  await hit('[data-channel="1"]');
  assert.equal(await page.js('document.querySelector("#chat-text").value'), '');
  await page.js('document.querySelector("#chat-text").value = "/support [2:177:6]"');
  await hit('#chat-form [type="submit"]');
  assert.equal(await page.js('sent.length'), 3);
  await hit('[data-channel="3"]');
  await hit('#chat-form [type="submit"]');
  assert.deepEqual(await page.js('sent.at(-1)'), { path: '/api/chat/channels/3/lines', body: { text: draft } });
  assert.equal(await page.js('document.querySelector(".alliance-command + a").getAttribute("href")'), '/galaxy?at=2:177:6');
  assert.match(await page.js('document.querySelector(".chat-log").textContent'), /1200 crystal/);
  assert.equal(await page.js('document.querySelectorAll(".chat-log img").length'), 0);
  assert.equal(await fits(), true);
  await page.js('draft("@HelpBot private")');
  await hit('#chat-form [type="submit"]');
  assert.equal(await page.js('sent.length'), 4);
  await hit('[data-channel="4"]');
  assert.equal(await page.js('document.querySelector(".chat-helpbot").hidden'), false);
  await page.click('[data-ask-bot]');
  assert.equal(await page.js('document.querySelector("#chat-text").value'), '@HelpBot ');
  await page.js('draft("/helpbot " + "x".repeat(51))');
  await hit('#chat-form [type="submit"]');
  assert.equal(await page.js('sent.length'), 4);
  await page.js('window.botAnswer = {answer:"<img> Private tip",chapter:"research",title:"Research"}, draft("@HeLpBot Where to start?")');
  await hit('#chat-form [type="submit"]');
  assert.deepEqual(await page.js('sent.at(-1)'), {path:'/api/chat/channels/4/helpbot',body:{question:'Where to start?',locale:'en-US'}});
  assert.equal(await page.js('document.querySelector(".chat-helpbot aside a").getAttribute("href")'), '/help/research');
  assert.equal(await page.js('document.querySelector(".chat-helpbot img")'), null);
  assert.doesNotMatch(await page.js('document.querySelector(".chat-log").textContent'), /Where to start|Private tip/);
  assert.equal(await page.js('document.documentElement.scrollWidth'), 320);
  await hit('[data-close-bot]');
  assert.equal(await page.js('document.querySelector(".chat-helpbot aside").hidden'), true);
  await page.js('window.botAnswer = {answer:null}, draft("/helpbot again")');
  await hit('#chat-form [type="submit"]');
  assert.equal(await page.js('sent.at(-1).body.question'), 'again');
  assert.equal(await page.js('document.querySelector(".chat-helpbot aside a")'), null);
  assert.equal(await page.js('document.querySelector("#chat-text").value'), '/helpbot again');
  await hit('[data-channel="3"]');
  assert.equal(await page.js('document.querySelector(".chat-helpbot").hidden'), true);
  await page.js('kick()');
  assert.equal(await page.js('document.querySelector("#chat-form")'), null);
  assert.match(await page.js('document.querySelector("#root").textContent'), /no longer available/);
});
