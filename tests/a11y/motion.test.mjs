// A11-011. Run with node --test tests/a11y/motion.test.mjs and CHROME set.
// Exercise the real CSS and motion controller in an isolated browser tab.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const source = path => readFileSync(new URL('../../crates/app-web-frontend/src/' + path, import.meta.url), 'utf8');
const styles = ['tokens', 'base', 'components', 'shell', 'gameplay', 'page_head', 'homeworld', 'account', 'social', 'resource_pictures', 'portrait_light'];
const css = styles.map(name => source('styles/' + name + '.css')).join('\n');
const portraits = [...new Set([...css.matchAll(/\[data-art="([a-z0-9_]+)"\]/g)].map(match => match[1]))];
const resources = ['metal', 'crystal', 'deuterium', 'energy', 'darkMatter'];
const weapons = ['gauss_cannon', 'light_laser', 'heavy_laser', 'ion_cannon', 'plasma_turret'];
const effects = [
  ...portraits.map(name => `<div class="order-card"><div class="art" data-art="${name}" data-effects-ready>${weapons.includes(name) || name.endsWith('_shield_dome') ? '<span class="emission"></span>' : ''}${weapons.includes(name) ? '<span class="rest-frame"></span>' : ''}</div></div>`),
  '<div class="order-card"><div class="art" data-art="solar_plant" data-portrait-light="night" data-effects-ready></div></div>',
  ...resources.map(name => `<div class="resource"><span class="i-${name} resource-picture" data-effects-ready><img alt=""></span></div>`),
  '<div class="shop-card"><div class="shop-art"></div></div>',
  '<div class="page-head" data-head="buildings"><div class="page-picture" data-effects-ready></div></div>',
  '<div class="art" id="loading" data-art="cruiser"></div>',
  '<div class="homeworld is-moving"><div class="scene-impact has-smoke has-shield"><span></span></div></div>'
].join('');
const selectors = ['output-choices', 'category-picker', 'vacation-starts'];
const choices = selectors.map(name => `<div class="${name}"><button aria-pressed="true">A</button><button aria-pressed="false">B</button></div>`).join('')
  + '<ul class="chat-suggestions"><li aria-selected="true">Alpha</li><li aria-selected="false">Beta</li></ul>'
  + '<span class="tab active">A</span><button class="colony-choice" aria-current="true">B</button>'
  + '<label class="segmented"><input type="radio" checked><span>C</span></label>';

// Count even slight intensity peaks, including across iteration boundaries.
// This guards authored pulse cadence per channel, not pixel luminance or area.
function pulses({ duration, direction, frames }) {
  const samples = [];
  for (let cycle = 0; cycle < 6; cycle++) {
    const reverse = direction.startsWith('alternate') ? (cycle % 2 === 1) !== direction.endsWith('reverse') : direction === 'reverse';
    for (const [offset, value] of reverse ? frames.toReversed() : frames) {
      if (value === samples.at(-1)?.value) continue;
      samples.push({ time: duration * (cycle + (reverse ? 1 - offset : offset)), value });
    }
  }
  const peaks = samples.filter(({ value }, i) => value > samples[i - 1]?.value && value > samples[i + 1]?.value);
  return Math.max(0, ...peaks.map(({ time }, i) => peaks.slice(i).filter(peak => peak.time - time < 1000).length));
}

test('a fast burst across a cycle boundary fails the flash guard', () => {
  const frames = [[0, 0], [.05, 1], [.1, 0], [.15, 1], [.2, 0], [.8, 0], [.85, 1], [.9, 0], [.95, 1], [1, 0]];
  assert.equal(pulses({ duration: 2000, direction: 'normal', frames }), 4);
});

test('game effects respect motion changes, pulse limits and non-colour cues', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.device({ 'prefers-reduced-motion': 'no-preference' });
  const components = source('client/components.js');
  const costs = components.slice(components.indexOf('  const RESOURCE_LABELS'), components.indexOf('  function queueItem'));
  await page.js(`(() => {
    const meta = () => '', motionChoice = { get: () => '' };
    const t = (key, values) => key + (values?.amount ?? ''), icon = name => '<i class="icon i-' + name + '"></i>';
    const escapeHtml = String, numeric = Number, formatNumber = String;
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    ${source('client/tooltip.js').split('\n').find(line => line.includes('const tipText ='))}
    ${costs}
    document.body.innerHTML = ${JSON.stringify(effects + choices)} + costList({ metal: 60, crystal: 15 }, { metal: 55, crystal: 15 });
    ${source('client/motion_setting.js')}
    document.addEventListener('motionchange', () => document.querySelector('.homeworld').classList.toggle('is-moving', moves()));
  })()`);
  assert.equal(await page.js("document.querySelector('#loading').getAnimations({subtree:true}).length"), 0);
  const tracks = await page.js(`document.getAnimations().map(animation => {
    const {duration, direction} = animation.effect.getTiming();
    // Chromium omits custom properties from computed Web Animation keyframes.
    const rule = [...document.styleSheets[0].cssRules].find(css => css instanceof CSSKeyframesRule && css.name === animation.animationName);
    if (!rule) throw Error('missing keyframes for ' + animation.animationName);
    const frames = [...rule.cssRules].flatMap(key => {
      const value = key.style.getPropertyValue('--shot-power') || key.style.opacity;
      return value ? key.keyText.split(',').map(offset => [parseFloat(offset) / 100, Number(value)]) : [];
    }).sort(([a], [b]) => a - b);
    return { name: animation.animationName, duration, direction, frames };
  })`);
  for (const name of ['wing-burst', 'deck-salvo', 'spinal-cannon', 'tank-vent', 'loading-bay', 'crane-beacon', 'collector-glint', 'solar-beacon', 'fortress-focus', 'fortress-fire', 'bomb-release', 'shield-waver', 'shield-volley', 'missile-exhaust', 'ignition', 'metal-sheen', 'crystal-glint', 'deuterium-rise', 'energy-flare', 'dark-orbit', 'shop-glint', 'scene-light']) {
    assert.ok(tracks.some(track => track.name === name), name);
  }
  assert.equal(Math.max(...tracks.filter(track => track.name === 'deck-salvo').map(pulses)), 3);
  for (const track of tracks) assert.ok(pulses(track) <= 3, JSON.stringify(track));
  t.diagnostic(`${portraits.length} portraits and ${tracks.length} animation tracks exercised`);
  const burst = name => {
    const {duration,frames} = tracks.find(track => track.name === name);
    const exposed = frames.filter(([,opacity]) => opacity < .5);
    return duration * (exposed.at(-1)[0] - exposed[0][0]);
  };
  const rack = tracks.find(track => track.name === 'launcher-row');
  const salvo = tracks.find(track => track.name === 'ignition');
  assert.equal(rack.duration, 3 * salvo.duration);
  assert.equal(salvo.frames.filter(([,opacity]) => opacity === 1).length, 4);
  const rows = await page.js(`(() => {
    const launcher = document.querySelector('[data-art="rocket_launcher"]');
    const move = launcher.getAnimations({subtree:true}).find(a => a.animationName === 'launcher-row');
    const rows = [0,1,2].map(row => {
      move.currentTime = move.effect.getTiming().delay + move.effect.getTiming().duration * (row + .25) / 3;
      return getComputedStyle(launcher,'::before').translate;
    });
    move.currentTime = 0;
    return rows;
  })()`);
  assert.equal(new Set(rows).size,3);
  assert.ok(burst('gauss-shot') >= 240);
  for (const name of ['gauss-charge','gauss-pressure','capacitor']) {
    assert.equal(tracks.find(track => track.name === name).duration, tracks.find(track => track.name === 'gauss-shot').duration);
  }
  assert.ok(burst('laser-shot') < 250);
  assert.ok(burst('heavy-shot') > 1200);
  assert.ok(burst('ion-shot') >= 950);
  assert.ok(burst('plasma-shot') > 700);
  for (const name of ['laser-pulse','twin-charge','ion-charge','capacitor','plasma-burst']) {
    const track = tracks.find(track => track.name === name);
    assert.ok(track, name);
    assert.equal(Math.max(...track.frames.map(([,v])=>v)),1,name);
  }
  // The station holds its primary beam while the impact ripple spreads.
  const shot = await page.js(`(() => {
    const station = document.querySelector('[data-art="deathstar"]');
    const tracks = station.getAnimations({subtree:true});
    const frame = progress => {
      for (const track of tracks) {
        const { duration, delay } = track.effect.getTiming();
        track.pause();
        track.currentTime = duration * progress + delay;
      }
      const beam = getComputedStyle(station, '::before');
      return { opacity: Number(beam.opacity), image: beam.backgroundImage,
        lens: Number(getComputedStyle(station, '::after').opacity) };
    };
    const build = frame(.38), start = frame(.54), end = frame(.77);
    const duration = tracks.find(a => a.animationName === 'fortress-fire').effect.getTiming().duration;
    station.removeAttribute('data-effects-ready');
    const stopped = station.getAnimations({subtree:true}).length === 0;
    station.setAttribute('data-effects-ready', '');
    return { build, start, end, duration, stopped };
  })()`);
  assert.ok(shot.stopped && shot.build.opacity === 0 && shot.build.lens > .5);
  assert.ok(shot.duration * (.77 - .54) >= 2000, 'full beam holds for at least two seconds');
  for (const frame of [shot.start, shot.end]) {
    assert.equal(frame.opacity, 1);
    assert.match(frame.image, /rgb\(255, 255, 255\)/);
    assert.match(frame.image, /rgb\(255, 8, 38\)/);
  }
  assert.notEqual(shot.start.image, shot.end.image, 'the impact ripple expands independently of the beam');
  // Independent equipment slots recolor the emission, not the ship or sky.
  const beams = await page.js(`(() => {
    const root = document.documentElement;
    const style = (selector, pseudo) => getComputedStyle(document.querySelector(selector), pseudo);
    const art = key => '[data-art="' + key + '"]';
    const names = document.getAnimations().map(a => a.animationName).sort().join();
    const before = style(art('light_laser') + ' .emission').display;
    Object.assign(root.dataset, {fleetBeam:'pink', defenseBeam:'green', domeShield:'pink'});
    const colors = {
      before,
      fleet: style(art('cruiser'), '::after').getPropertyValue('--fleet-beam'),
      fortress: style(art('deathstar')).getPropertyValue('--fx-laser-red'),
      defense: style(art('light_laser') + ' .emission').backgroundColor,
      dome: style(art('large_shield_dome'), '::before').getPropertyValue('--impact'),
      unchanged: document.getAnimations().map(a => a.animationName).sort().join() === names
    };
    delete root.dataset.defenseBeam;
    return {...colors, removed: style(art('light_laser') + ' .emission').display};
  })()`);
  assert.deepEqual(beams, {before:'none', fleet:'#ff2799', fortress:'#ff2799',
    defense:'rgb(34, 255, 115)', dome:'#ff2799', unchanged:true, removed:'none'});
  const still = `document.documentElement.dataset.motion === 'reduced' && document.getAnimations().length === 0`;
  await page.device({ 'prefers-reduced-motion': 'reduce' });
  assert.ok(await page.until(still, 3000), 'device preference stops active effects');
  await page.js("document.documentElement.style.setProperty('--motion','reduced')");
  await page.device({ 'prefers-reduced-motion': 'no-preference' });
  await page.js("document.dispatchEvent(new Event('lookchange'))");
  assert.ok(await page.until(still, 3000), 'account preference keeps effects off');
  for (const value of ['none', 'active']) {
    await page.device({ 'forced-colors': value });
    assert.ok(await page.js(`matchMedia('(forced-colors: ${value})').matches`));
    const result = await page.js(`(() => {
      const all = selector => [...document.querySelectorAll(selector)];
      const line = node => getComputedStyle(node).textDecorationLine;
      return {
        chosen: all('[aria-pressed=true],[aria-selected=true]').map(line),
        others: all('[aria-pressed=false],[aria-selected=false]').map(line),
        tabs: all('.tab.active,.colony-choice,.segmented span').map(line),
        warning: all('.cost .i-warning').length,
        tip: document.querySelector('.cost .is-short')?.dataset.tip,
        shortage: document.querySelector('.cost .is-short .sr-only:last-child')?.textContent
      };
    })()`);
    assert.deepEqual(result.chosen, Array(4).fill('underline'));
    assert.deepEqual(result.others, Array(4).fill('none'));
    if (value === 'active') assert.deepEqual(result.tabs, Array(3).fill('underline'));
    assert.equal(result.warning, 1);
    assert.ok(result.tip.endsWith('shell.cost.missing5'));
    assert.equal(result.shortage, 'shell.cost.missing5');
  }
});
