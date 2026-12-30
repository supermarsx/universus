import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {browser} from '../admin-configuration/driver.mjs';
import {withFonts} from '../browser-fonts.mjs';

const read = path => readFileSync(new URL('../../crates/'+path, import.meta.url), 'utf8');
const css = withFonts(['tokens','base','shell','components','gameplay','account','social'].map(file =>
  read('app-web-frontend/src/styles/'+file+'.css')).join('\n'));
const admin = ['admin','players'].map(file => read('app-admin-web/src/styles/'+file+'.css')).join('\n');
const palettes = read('app-web-frontend/src/look.rs');
const vars = ['void','deck','surface','raised','hover','line','line-strong','text','muted','sun','sun-bright','on-sun','ice'];
function theme(name) {
  const block = palettes.split('"'+name+'"')[1].split(']')[0];
  const colors = block.match(/#[a-f0-9]{6}/gi);
  assert.equal(colors.length,vars.length);
  return vars.map((v,i)=>'--'+v+':'+colors[i]).join(';');
}

test('selection stays distinct without side bars, and keyboard focus remains visible',async t=>{
  const chrome = await browser();
  t.after(()=>chrome.close());
  const tab = await chrome.tab();
  await tab.js(`document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css+'\n'+admin)}`);
  for (const width of [390,1280]) {
    await tab.size(width,800);
    for(const style of ['command','command-light','polar','polar-light']) {
      const result = await tab.js(`(() => {
        document.documentElement.style.cssText=${JSON.stringify(theme(style))};
        document.body.className='app';
        document.body.innerHTML='<div class="rail"><a class="nav-link active" aria-current="page" href="#home">Overview</a></div>'+
          '<button class="colony-choice" aria-current="true">Home</button>'+
          '<div class="field-menu"><div role="option" aria-selected="true">Selected</div></div>'+
          '<button class="tree-choice" aria-current="true">Research</button>'+
          '<button class="message-line" aria-current="true">Mail</button>'+
          '<div class="admin"><table class="player-results"><tbody><tr><td><input class="pick" type="checkbox" checked></td></tr></tbody></table></div>';
        const nodes=[...document.querySelectorAll('.nav-link,.colony-choice,[role=option],.tree-choice,.message-line,tr')];
        return [getComputedStyle(nodes[0],'::before').content, getComputedStyle(nodes[2],'::before').content,
          nodes.every(el=>{
            const s=getComputedStyle(el);
            return s.boxShadow==='none' && s.borderInlineStartWidth===s.borderInlineEndWidth && s.backgroundColor!=='rgba(0, 0, 0, 0)';
          })];
      })()`);
      assert.deepEqual(result,['none','"✓"',true],style+' '+width);
      await tab.key('Tab');
      assert.ok(await tab.js('document.activeElement.matches(":focus-visible") && parseFloat(getComputedStyle(document.activeElement).outlineWidth)>=2'));
    }
  }
});
