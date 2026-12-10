(() => {
  const out = (findings, extra) => {
    parent.postMessage({ boardCheck: Object.assign({ findings }, extra || {}) }, '*');
  };
  const family = () => {
    const frame = document.querySelector('x-dc > :is(div, main), body > :is(div, main)');
    return (frame ? getComputedStyle(frame).fontFamily : 'Geist').split(',')[0].trim().replace(/^["']|["']$/g, '');
  };
  const query = () => '16px "' + family() + '"';
  const run = () => {
    const findings = [];
    const frame = document.querySelector('x-dc > :is(div, main), body > :is(div, main)');
    if (!frame) return out(['no board frame (the first div or main under x-dc or body)']);
    const F = frame.getBoundingClientRect();
    const visible = (el) => {
      const r = el.getBoundingClientRect();
      if (r.width < 1 || r.height < 1) return false;
      for (let e = el; e && e !== frame.parentElement; e = e.parentElement) {
        const s = getComputedStyle(e);
        if (s.display === 'none' || s.visibility === 'hidden' || +s.opacity === 0) return false;
      }
      return true;
    };
    const label = (el) => {
      const a = el.getAttribute('aria-label');
      const t = (a || el.textContent || '').replace(/\s+/g, ' ').trim();
      return '<' + el.tagName.toLowerCase() + '> "' + (t.length > 40 ? t.slice(0, 40) + '…' : t) + '"';
    };
    const overlaps = (a, b) =>
      Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 &&
      Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1;
    const pairs = (items, where) => {
      for (let i = 0; i < items.length; i++)
        for (let j = i + 1; j < items.length; j++) {
          const [a, ra] = items[i], [b, rb] = items[j];
          if (a.contains(b) || b.contains(a)) continue;
          if (overlaps(ra, rb)) findings.push(where + ' controls overlap: ' + label(a) + ' and ' + label(b));
        }
    };
    const positioned = (el) => ['absolute', 'fixed', 'sticky'].includes(getComputedStyle(el).position);

    let band = null;
    const home = frame.querySelector('[aria-label="Home"]');
    if (home) {
      for (let e = home.parentElement; e && e !== frame; e = e.parentElement) {
        if (positioned(e)) { band = e; break; }
      }
      if (band) {
        const B = band.getBoundingClientRect();
        if (B.top - F.top < F.height / 2) band = null;
      }
    }
    if (band) {
      const B = band.getBoundingClientRect();
      const gap = F.bottom - B.bottom;
      if (gap < -1 || gap > 40)
        findings.push('band is not at the foot: its bottom is ' + Math.round(gap) + 'px from the board\'s');
      const items = [...band.querySelectorAll('a, button, [role="tab"], [aria-current]')]
        .concat([...band.querySelectorAll('span, div')].filter((e) => e.querySelector(':scope > svg') && e.textContent.trim()))
        .filter(visible);
      pairs([...new Set(items)].map((e) => [e, e.getBoundingClientRect()]), 'band');
    }

    const headerLimit = F.top + 130;
    const header = [...frame.querySelectorAll('a, button, [role="button"], h1, h2')]
      .filter((e) => visible(e) && !(band && band.contains(e)))
      .filter((e) => !e.closest('[role="dialog"], [role="menu"]'))
      .map((e) => [e, /^H[12]$/.test(e.tagName) ? (ownTextBox(e) || e.getBoundingClientRect()) : e.getBoundingClientRect()])
      .filter(([e, r]) => (r.top + r.bottom) / 2 < headerLimit && !positionedSheet(e));
    function positionedSheet(e) {
      for (let p = e; p && p !== frame; p = p.parentElement) {
        if (positioned(p) && p.getBoundingClientRect().top - F.top > 140) return true;
      }
      return false;
    }
    pairs(header, 'header');

    const reported = [];
    for (const el of frame.querySelectorAll('*')) {
      if (el === band || (band && band.contains(el))) continue;
      if (!positioned(el) || !visible(el)) continue;
      if (getComputedStyle(el).position !== 'fixed' && el.offsetParent !== frame) continue;
      if (reported.some((r) => r.contains(el))) continue;
      const r = el.getBoundingClientRect();
      const edges = [];
      if (r.left < F.left - 1) edges.push('left by ' + Math.round(F.left - r.left) + 'px');
      if (r.right > F.right + 1) edges.push('right by ' + Math.round(r.right - F.right) + 'px');
      if (r.top < F.top - 1) edges.push('top by ' + Math.round(F.top - r.top) + 'px');
      if (r.bottom > F.bottom + 1) edges.push('bottom by ' + Math.round(r.bottom - F.bottom) + 'px');
      if (edges.length) {
        reported.push(el);
        findings.push('leaves the board frame (' + edges.join(', ') + '): ' + label(el));
      }
    }

    for (const el of frame.querySelectorAll('*')) {
      if (!visible(el) || el.tagName === 'svg' || el.closest('svg')) continue;
      const r = ownTextBox(el);
      if (!r || r.top >= F.bottom) continue;
      const verdict = textVerdict(el, r);
      if (verdict) findings.push(verdict + ': ' + label(el));
    }
    function ownTextBox(el) {
      let box = null;
      for (const n of el.childNodes) {
        if (n.nodeType !== 3 || !n.textContent.trim()) continue;
        const range = document.createRange();
        range.selectNodeContents(n);
        const r = range.getBoundingClientRect();
        if (r.width < 1) continue;
        box = box
          ? { left: Math.min(box.left, r.left), right: Math.max(box.right, r.right), top: Math.min(box.top, r.top), bottom: Math.max(box.bottom, r.bottom) }
          : { left: r.left, right: r.right, top: r.top, bottom: r.bottom };
      }
      return box;
    }
    function truncates(s) {
      return s.textOverflow === 'ellipsis' || (s.webkitLineClamp && s.webkitLineClamp !== 'none');
    }
    function textVerdict(el, r) {
      let scrollsX = false, scrollsY = false;
      for (let a = el; a && a !== frame.parentElement; a = a.parentElement) {
        const s = getComputedStyle(a);
        if (truncates(s)) return null;
        if (s.display === 'inline' || s.display === 'contents') continue;
        const A = a.getBoundingClientRect();
        const outX = r.left < A.left - 1 || r.right > A.right + 1;
        const outY = r.top < A.top - 1 || r.bottom > A.bottom + 1;
        const hides = (o) => o === 'hidden' || o === 'clip';
        const scrolls = (o) => o === 'auto' || o === 'scroll';
        if (!scrollsX && outX && hides(s.overflowX))
          return a === frame ? 'text runs off the board' : a === el ? 'text is clipped by its box' : 'text is clipped by ' + label(a);
        if (!scrollsY && a !== frame && outY && hides(s.overflowY))
          return a === el ? 'text is clipped by its box' : 'text is clipped by ' + label(a);
        if (a === el && !hides(s.overflowX) && !scrolls(s.overflowX) && outX) return 'text overflows its box';
        scrollsX = scrollsX || scrolls(s.overflowX);
        scrollsY = scrollsY || scrolls(s.overflowY);
      }
      return null;
    }
    out([...new Set(findings)], { font: document.fonts.check(query()), fontFamily: family() });
  };
  const settle = () => {
    const ready = () => setTimeout(run, 50);
    if (document.fonts && document.fonts.ready) document.fonts.load(query()).then(() => document.fonts.ready).then(ready, ready);
    else ready();
  };
  if (document.readyState === 'complete') settle();
  else window.addEventListener('load', settle, { once: true });
})();
