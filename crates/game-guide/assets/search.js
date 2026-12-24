  // --- Finding. No page is needed, so the tests run this alone. ----------------

  const MOST_WORDS = 10;
  const MOST_HITS = 20;
  const AROUND = 70;
  /** Words that a question has in it, but nobody looks for, in all languages. */
  const FILLERS = new Set(`a an and are as at be but by can cannot could did do does for from get have how i if in is it its many me much my no not of on or should so that the their them there they this to was we what when where which who why will with you your
    o os as um uma uns de do da dos das em no na nos nas para por pelo pela com sem que e ou se eu me meu minha meus minhas tu teu tua nao mais muito muita muitos quanto quanta quantos quantas como onde quando qual quais porque foi ser esta estao tem ter posso pode fazer faco ha isto ao aos quem
    el la los las lo un unos unas y del al en con sin es son mi mis tu tus su sus no si yo te le les cuanto cuanta cuantos cuantas donde cuando cual cuales porque puedo puede hacer hago hay esto quien muy tengo ha estan
    le les une des du et ou est sont je j ma mon mes tes ton ta vos votre vous ce cette ces il elle ils on ne pas plus dans sur pour par avec sans qui quoi quel quelle quels quelles comment combien ou quand pourquoi peut puis faire fait ai avoir a au aux d l s n c y m t qu
    der die das den dem ein eine einen einem einer und oder ist sind ich mein meine meinen meiner mich mir du dein deine wie wo wer was wann warum welche welcher welches viel viele nicht kein keine zu zum zur im in am an auf aus bei mit fur von vom es er sie man kann konnen hat habe haben wird werden gibt
    il lo gli i uno e o di del della dei delle dello da dal in nel nella con su per tra che chi cosa come dove quando quanto quanta quanti quante quale quali perche mio mia miei mie tuo tua mi ti si non sono ho hai ha posso puo fare faccio piu molto`.split(/\s+/));

  /** Small letters without accents, one for one, so that places stay the same. */
  const fold = (text) => text.replace(/[^\0-\x7f]/g, (letter) => {
    const plain = letter.normalize('NFD')[0].toLowerCase();
    return plain.length === 1 ? plain : letter;
  }).toLowerCase();
  const wordsOf = (text) => text.match(/[\p{L}\p{N}_]+/gu) || [];

  /**
   * How many letters are wrong, missing, too many or swapped, at most `limit`.
   * The end of `known` may be missing: somebody is still typing.
   */
  function mistakes(typed, known, limit) {
    let before = null;
    let last = Array.from({ length: known.length + 1 }, (_, at) => at);
    for (let row = 1; row <= typed.length; row += 1) {
      const now = [row];
      for (let at = 1; at <= known.length; at += 1) {
        const same = typed[row - 1] === known[at - 1];
        now[at] = Math.min(last[at] + 1, now[at - 1] + 1, last[at - 1] + (same ? 0 : 1));
        if (before && at > 1 && typed[row - 1] === known[at - 2] && typed[row - 2] === known[at - 1]) now[at] = Math.min(now[at], before[at - 2] + 1);
      }
      if (Math.min(...now) > limit) return limit + 1;
      before = last;
      last = now;
    }
    return Math.min(...last);
  }

  /**
   * Points of a text for a word: 3 if it is one of its words, 2 if one begins
   * with it, 1 if it is inside of one. Short words are inside of too many.
   */
  function points(text, word) {
    let best = 0;
    for (let at = text.indexOf(word); at >= 0 && best < 3; at = text.indexOf(word, at + 1)) {
      const begins = at === 0 || !/[\p{L}\p{N}]/u.test(text[at - 1]);
      const ends = !/[\p{L}\p{N}]/u.test(text[at + word.length] || ' ');
      best = Math.max(best, begins && ends ? 3 : begins ? 2 : word.length > 3 ? 1 : 0);
    }
    return best;
  }

  /** Pairs of letters that two texts share, from 0 to 1. */
  function likeness(one, other) {
    const pairs = (text) => new Set(wordsOf(text).flatMap((word) => Array.from(word.slice(1), (letter, at) => word[at] + letter)));
    const [mine, theirs] = [pairs(one), pairs(other)];
    return [...mine].filter((pair) => theirs.has(pair)).length / Math.max(1, Math.min(mine.size, theirs.size));
  }

  /**
   * Makes the search for some rows: `[address, title, heading, text, more]`.
   * `more` are words that readers use for it and the page does not.
   */
  function searchIn(rows) {
    const pages = new Map();
    const places = rows.map(([address, title, heading, text, more = '']) => {
      const place = { address, title, heading, text, page: address.split('#')[0], in: [fold(heading), fold(title), fold(text), fold(more)] };
      if (!pages.has(place.page)) pages.set(place.page, []);
      pages.get(place.page).push(place);
      return place;
    });
    const known = [...new Set(places.flatMap((place) => place.in.flatMap(wordsOf)))];

    /** What the word may mean: `[word, how sure]`. */
    function meant(word) {
      const found = [];
      const is = places.some((place) => place.in.some((text) => points(text, word)));
      if (is) found.push([word, 1]);
      if (word.length > 4) {
        // Another ending: `lost ships` also finds `ship`.
        const stem = word.slice(0, Math.max(4, Math.ceil(word.length * .7)));
        for (const other of known) if (other !== word && other.startsWith(stem) && Math.abs(other.length - word.length) < 4) found.push([other, is ? .4 : .7]);
      }
      const limit = is || word.length < 4 ? 0 : word.length < 8 ? 1 : 2;
      for (let allowed = 1; allowed <= limit; allowed += 1) {
        const near = known.filter((other) => (other[0] === word[0] || other[1] === word[0] || other[0] === word[1]) && mistakes(word, other, allowed) <= allowed);
        if (near.length) { found.push(...near.map((other) => [other, .8])); break; }
      }
      if (!found.length && word.length > 5) {
        // The same beginning, or a word made of several: `Bauschleife`.
        const stem = word.slice(0, Math.max(4, Math.ceil(word.length * .55)));
        for (const other of known) if (other.startsWith(stem) || (other.length > 3 && word.includes(other))) found.push([other, .6]);
      }
      return found.slice(0, 24);
    }

    /** Looks for one word everywhere. */
    function lookFor(word) {
      const choices = meant(word);
      const at = new Map();
      const on = new Set();
      for (const place of places) {
        const best = place.in.map((text) => Math.max(0, ...choices.map(([other, sure]) => sure * points(text, other))));
        if (!best.some(Boolean)) continue;
        at.set(place, best);
        on.add(place.page);
      }
      return { word, choices: choices.map(([other]) => other), at, on, weight: Math.log(1 + pages.size / Math.max(1, on.size)) };
    }

    /** Some words around the first place where one of them stands. */
    function excerpt(place, words) {
      const [, , folded] = place.in;
      const found = words.map((word) => folded.indexOf(word)).filter((at) => at >= 0);
      const first = found.length ? Math.min(...found) : 0;
      let from = Math.max(0, first - AROUND);
      let to = Math.min(place.text.length, first + 2 * AROUND);
      if (from > 0) from = Math.min(first, place.text.indexOf(' ', from) + 1);
      if (to < place.text.length) to = Math.max(first, place.text.lastIndexOf(' ', to));
      return `${from > 0 ? '… ' : ''}${place.text.slice(from, to)}${to < place.text.length ? ' …' : ''}`;
    }

    const show = (place, words) => ({ address: place.address, title: place.title, heading: place.heading, excerpt: excerpt(place, words), words });

    function search(asked) {
      const typed = [...new Set(wordsOf(fold(asked.slice(0, 200))))].map((word) => word.slice(0, 40));
      const telling = typed.filter((word) => word.length > 1 && !FILLERS.has(word));
      const looked = (telling.length ? telling : typed).slice(0, MOST_WORDS).map(lookFor).filter(({ on }) => on.size);
      if (!looked.length) return [];
      const all = looked.reduce((sum, { weight }) => sum + weight, 0);
      const words = [...new Set(looked.flatMap(({ choices }) => choices))].sort((one, other) => other.length - one.length);
      const hits = [];
      for (const [page, sections] of pages) {
        const share = looked.reduce((sum, { on, weight }) => sum + (on.has(page) ? weight : 0), 0) / all;
        if (!share) continue;
        // What the whole page says of it: a chapter about it stands above one that mentions it.
        const ofPage = looked.reduce((sum, { at, weight }) => sum + weight * sections.filter((place) => at.has(place)).length / (2 + sections.length), 0);
        const found = sections.map((place) => {
          let sum = ofPage;
          let own = false;
          let whole = true;
          let named = false;
          for (const { at, weight } of looked) {
            const [heading = 0, title = 0, text = 0, more = 0] = at.get(place) || [];
            own ||= heading > 0 || text > 0 || more > 0 || (!place.heading && title > 0);
            whole &&= at.has(place);
            // A chapter with the word in its name is about it, whatever else was asked.
            named ||= !place.heading && title >= 1.4;
            sum += weight * (4 * heading + (place.heading ? 2 : 5) * title + text + 3 * more);
          }
          return { place, sum, own, step: whole || named ? 3 : share > .999 ? 2 : share >= .4 ? 1 : 0 };
          // The title alone would bring every section of its page.
        }).filter(({ own }) => own).sort((one, other) => other.step - one.step || other.sum - one.sum);
        // Where the words are spread over a page, its best section is enough.
        hits.push(...found.filter(({ step }, at) => step === 3 || at === 0));
      }
      const most = Math.max(...hits.map(({ step }) => step), 0);
      return hits.filter(({ step }) => step > 0 || most === 0)
        .sort((one, other) => other.step - one.step || other.sum - one.sum).slice(0, MOST_HITS)
        .map(({ place }) => show(place, words));
    }

    /** The pages that come nearest if nothing was found. */
    search.nearest = (asked) => {
      const folded = fold(asked.slice(0, 200));
      return [...pages.values()].map((sections) => ({
        place: sections[0], like: Math.max(...sections.map((place) => likeness(folded, place.in[1]) + likeness(folded, place.in[0]) / 2))
      })).sort((one, other) => other.like - one.like).slice(0, 3).map(({ place }) => show(place, []));
    };
    return search;
  }

  /** Cuts a text into pieces, those that were looked for marked. */
  function marked(text, words) {
    const folded = fold(text);
    const pieces = [];
    let at = 0;
    while (at < text.length) {
      let next = text.length;
      let long = 0;
      for (const word of words) {
        let found = folded.indexOf(word, at);
        // Short words are marked only where a word begins.
        while (word.length < 4 && found > 0 && /[\p{L}\p{N}]/u.test(folded[found - 1])) found = folded.indexOf(word, found + 1);
        if (found >= 0 && (found < next || (found === next && word.length > long))) [next, long] = [found, word.length];
      }
      if (next > at) pieces.push([text.slice(at, next), false]);
      if (long) pieces.push([text.slice(next, next + long), true]);
      at = next + long;
    }
    return pieces;
  }
