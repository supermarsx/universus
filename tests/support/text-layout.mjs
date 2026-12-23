// What a reader would notice about the texts of a page: cut off, on top of each other, or outside their box.
// Runs in the page: `(${textFaults})()` returns the faults as sentences.
export function textFaults() {
  const found = [];
  const name = (n) => `${(n.closest('[class]')?.className?.toString?.() || n.tagName).slice(0, 40)} "${n.textContent.trim().slice(0, 50)}"`;
  const chain = (n) => { const list = []; for (let e = n; e; e = e.parentElement) list.push([e, getComputedStyle(e)]); return list; };
  // Hidden for the eye but not for screen readers, such as the head of a table that is stacked on a phone.
  const shown = (n) => {
    const box = n.getBoundingClientRect();
    // checkVisibility knows the content of a closed <details>.
    return box.width > 2 && box.height > 2 && n.checkVisibility() && !n.closest('[hidden],dialog:not([open]),svg,canvas,option,select')
      && chain(n).every(([, s]) => s.visibility !== 'hidden' && s.display !== 'none' && !(s.clip !== 'auto' && s.position === 'absolute') && !/inset\((50|100)%/.test(s.clipPath));
  };
  const wide = document.documentElement.scrollWidth - window.innerWidth;
  if (wide > 0) found.push(`the page scrolls sideways by ${wide}`);
  const texts = [];
  for (const n of document.querySelectorAll('body *')) {
    const own = [...n.childNodes].filter((c) => c.nodeType === 3 && c.textContent.trim());
    if (!own.length || !shown(n)) continue;
    const parents = chain(n).filter(([e]) => e !== document.body && e !== document.documentElement);
    const cutting = parents.find(([, s]) => s.overflowX !== 'visible');
    // An ellipsis appears for a part of a pixel, which scrollWidth rounds away: the text itself is measured.
    const limit = cutting && ['hidden', 'clip'].includes(cutting[1].overflowX) && cutting[0].clientWidth > 2 ? cutting[0].getBoundingClientRect().right + 0.1 : Infinity;
    const fixed = parents.some(([, s]) => ['fixed', 'sticky'].includes(s.position));
    const frame = parents.find(([, s]) => ['auto', 'scroll'].includes(s.overflowX)
      || (s.display !== 'inline' && (parseFloat(s.borderLeftWidth) + parseFloat(s.borderRightWidth) > 0 || !/, 0\)$/.test(s.backgroundColor))));
    const edge = frame && !['auto', 'scroll'].includes(frame[1].overflowX) ? frame[0].getBoundingClientRect() : null;
    for (const node of own) {
      const range = document.createRange();
      range.selectNodeContents(node);
      for (const r of range.getClientRects()) {
        if (r.width <= 3 || r.height <= 3) continue;
        if (r.right > limit) found.push(`cut off: ${name(n)}`);
        else if (edge && (r.right > edge.right + 1 || r.left < edge.left - 1 || r.bottom > edge.bottom + 3)) found.push(`outside its box: ${name(n)}`);
        if (!fixed) texts.push([n, r]);
      }
    }
  }
  texts.forEach(([a, r], at) => texts.slice(at + 1).forEach(([b, q]) => {
    if (a.contains(b) || b.contains(a)) return;
    const x = Math.min(r.right, q.right) - Math.max(r.left, q.left);
    const y = Math.min(r.bottom, q.bottom) - Math.max(r.top, q.top);
    if (x > 3 && y > 5) found.push(`on top of each other: ${name(a)} and ${name(b)}`);
  }));
  return [...new Set(found)].slice(0, 12);
}

/** Adds one fault of each kind to the page: a check that does not find them proves nothing. */
export function plantFaults() {
  // By script, because the policy of the sites ignores style attributes.
  const add = (parent, tag, text, style) => {
    const n = document.createElement(tag);
    n.textContent = text;
    Object.assign(n.style, style);
    parent.append(n);
    return n;
  };
  const main = document.querySelector('main');
  add(main, 'div', 'planted cut text that is long', { width: '40px', overflow: 'hidden', whiteSpace: 'nowrap' });
  const box = add(main, 'div', '', { position: 'relative', height: '30px' });
  add(box, 'p', 'planted below', { position: 'absolute', top: '0', left: '0', margin: '0' });
  add(box, 'p', 'planted above', { position: 'absolute', top: '2px', left: '4px', margin: '0' });
  add(main, 'div', 'planted outside its narrow box', { width: '40px', border: '1px solid', whiteSpace: 'nowrap' });
  return true;
}

/** True if a list of faults names all that `plantFaults` added. */
export const findsPlanted = (faults) => ['cut off: ', 'on top of each other: ', 'outside its box: '].every((kind) => faults.some((fault) => fault.startsWith(kind) && fault.includes('planted')));
