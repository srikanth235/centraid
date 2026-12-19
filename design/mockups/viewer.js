// The clickable prototype: boards.json by page and group, one board in an iframe at its own size, scaled to fit.
// A link to a board navigates (#Name, with Back and Forward); data-next shows a toast; a click on anything else
// flashes every link. #group/Page/N lays out the boards of a group side by side. Dark sets data-theme on the
// board as it loads, the same as the render tools. Boards are same-origin, so serve design/mockups over HTTP.
(() => {
  const START = 'HomeWidgets';
  const themeKey = 'centraid-boards-theme';
  const systemDark = window.matchMedia('(prefers-color-scheme: dark)');
  const CARD_SCALE = 0.32;
  const $ = id => document.getElementById(id);
  const board = $('board'), frame = $('frame'), fit = $('fit'), grid = $('grid'), toast = $('toast');
  let pages = [], byName = Object.create(null), groups = [], cur = null, preference, toastTimer = 0;

  const esc = t => t.replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
  const route = () => {
    let h;
    try { h = decodeURIComponent(location.hash.slice(1)); } catch { return { board: START }; }
    const g = /^group\/(\w+)\/(\d+)$/.exec(h);
    if (g) { const found = groups.find(x => x.page.id === g[1] && x.index === Number(g[2])); if (found) return { group: found }; }
    return { board: byName[h] ? h : START };
  };
  const pageOf = r => r.group ? r.group.page : byName[r.board].page;

  function list() {
    const r = cur, page = pageOf(r), q = $('find').value.trim().toLowerCase();
    $('pages').innerHTML = pages.map(p => {
      const first = p.groups[0].boards[0].name;
      return `<a href="#${first}"${p === page ? ' aria-current="page"' : ''}>${esc(p.name)}</a>`;
    }).join('');
    const shown = q ? pages : [page];
    $('list').innerHTML = shown.flatMap(p => p.groups.map(g => {
      const items = g.boards.filter(b => !q || b.title.toLowerCase().includes(q) || b.name.toLowerCase().includes(q));
      if (!items.length) return '';
      const gi = groups.find(x => x.page === p && x.index === p.groups.indexOf(g));
      const here = r.group === gi ? ' aria-current="page"' : '';
      return `<a class="v-g" href="#group/${p.id}/${gi.index}"${here}>${esc(g.title)}</a>` + items.map(b =>
        `<a class="v-i" href="#${b.name}"${b.name === r.board ? ' aria-current="page"' : ''}>${esc(b.title)}</a>`).join('');
    })).join('');
    const on = $('list').querySelector('[aria-current]');
    if (on && !q) on.scrollIntoView({ block: 'nearest' });
  }

  const theme = () => preference ?? (systemDark.matches ? 'dark' : 'light');
  const paint = d => { if (d?.documentElement) d.documentElement.dataset.theme = theme(); };
  function applyTheme() {
    paint(document);
    const dark = theme() === 'dark';
    $('theme').textContent = dark ? 'Dark' : 'Light';
    $('theme').setAttribute('aria-pressed', String(dark));
    paint(board.contentDocument);
    for (const f of grid.querySelectorAll('iframe')) paint(f.contentDocument);
  }

  // The board's frame is the first div or main under x-dc or body; it states its width, and its height or grows.
  const frameOf = d => d.querySelector('x-dc > :is(div, main), body > :is(div, main)');
  function measure(d) {
    const f = frameOf(d);
    if (!f) return [d.documentElement.scrollWidth, d.documentElement.scrollHeight];
    return [Math.ceil(f.offsetWidth), Math.ceil(Math.max(f.offsetHeight, f.scrollHeight))];
  }

  function layout() {
    if (!cur || !cur.board || !board.dataset.w) return;
    const w = Number(board.dataset.w), h = Number(board.dataset.h), pad = 32;
    const fitH = h <= 1100 ? (fit.clientHeight - pad) / h : Infinity;
    const s = Math.min(1, (fit.clientWidth - pad) / w, fitH);
    board.style.width = w + 'px'; board.style.height = h + 'px';
    frame.style.transform = `scale(${s})`;
    frame.style.left = Math.max(16, (fit.clientWidth - w * s) / 2) + 'px';
    frame.style.height = h + 'px';
    $('size').textContent = `${w} × ${h}`;
  }

  function say(text) {
    toast.textContent = text; toast.classList.add('on');
    clearTimeout(toastTimer); toastTimer = setTimeout(() => toast.classList.remove('on'), 1800);
  }

  function hint(d) {
    if (d.getElementById('v-hint')) return;
    const s = d.createElement('style'); s.id = 'v-hint';
    s.textContent = 'html.v-hint :is(a[href],[data-next]){outline:2px solid var(--accent)!important;outline-offset:2px}';
    d.head.appendChild(s);
  }

  function wire() {
    const d = board.contentDocument, name = board.dataset.name;
    if (!name || !d?.documentElement || !d.URL.endsWith('/' + name + '.dc.html')) return;
    paint(d); hint(d);
    const size = () => {
      if (board.contentDocument !== d || board.dataset.name !== name) return;
      [board.dataset.w, board.dataset.h] = measure(d);
      layout();
    };
    size(); d.fonts.ready.then(size);
    d.addEventListener('click', e => {
      const t = e.target instanceof d.defaultView.Element ? e.target : null;
      const link = t && t.closest('a[href]'), next = t && t.closest('[data-next]');
      if (link) {
        const m = /^(?:\.\/)?(\w+)\.dc\.html$/.exec(link.getAttribute('href'));
        e.preventDefault();
        if (m && byName[m[1]]) location.hash = '#' + m[1]; else say('Not a board: ' + link.getAttribute('href'));
        return;
      }
      if (next) { e.preventDefault(); say('Not drawn yet: ' + next.dataset.next); return; }
      const root = d.documentElement; root.classList.add('v-hint'); setTimeout(() => root.classList.remove('v-hint'), 700);
    });
  }

  function showGroup(g) {
    frame.hidden = true; grid.hidden = false;
    delete board.dataset.name;
    board.removeAttribute('src');
    $('title').textContent = g.title; $('size').textContent = `${g.page.name} · ${g.boards.length} boards`;
    document.title = g.title + ' · Centraid boards';
    grid.innerHTML = g.boards.map(b => `<a class="v-card" href="#${b.name}"><div class="v-card__f"><iframe loading="lazy" tabindex="-1" aria-hidden="true" src="${b.name}.dc.html"></iframe></div>${esc(b.title)}</a>`).join('');
    for (const f of grid.querySelectorAll('iframe')) {
      f.style.width = '1440px'; f.style.height = '3200px'; f.style.transform = `scale(${CARD_SCALE})`;
      f.addEventListener('load', () => {
        const d = f.contentDocument; if (!d) return; paint(d);
        const fit = () => {
          if (!f.isConnected || f.contentDocument !== d) return;
          const [w, h] = measure(d), box = f.parentElement;
          f.style.width = w + 'px'; f.style.height = h + 'px';
          box.style.width = Math.round(w * CARD_SCALE) + 'px'; box.style.height = Math.round(Math.min(h, 1300) * CARD_SCALE) + 'px';
        };
        fit(); d.fonts.ready.then(fit);
      });
    }
  }

  function render() {
    cur = route();
    list();
    if (cur.group) { showGroup(cur.group); return; }
    const b = byName[cur.board];
    grid.hidden = true; grid.innerHTML = ''; frame.hidden = false;
    $('title').textContent = b.title; document.title = b.title + ' · Centraid boards';
    if (board.dataset.name !== b.name) {
      board.dataset.name = b.name; delete board.dataset.w;
      $('size').textContent = '';
      board.contentWindow.location.replace(b.name + '.dc.html');
    }
    fit.scrollTop = 0;
  }

  function validPages(input) {
    const nonempty = items => Array.isArray(items) && items.length > 0;
    const label = value => typeof value === 'string' && value.trim().length > 0;
    const unique = (value, seen) => {
      if (!label(value) || !/^\w+$/.test(value) || seen.has(value)) return false;
      seen.add(value);
      return true;
    };
    const ids = new Set(), names = new Set();
    return nonempty(input) && input.every(p =>
      unique(p?.id, ids) && label(p.name) && nonempty(p.groups) && p.groups.every(g =>
        label(g?.title) && nonempty(g.boards) && g.boards.every(b =>
          unique(b?.name, names) && label(b.title)
        )
      )
    ) && names.has(START);
  }

  async function loadPages() {
    let response;
    try {
      response = await fetch('boards.json');
    } catch (cause) {
      throw new Error('Cannot reach boards.json. Serve design/mockups over HTTP.', { cause });
    }
    if (!response.ok) throw new Error('Cannot load boards.json (HTTP ' + response.status + ').');
    let data;
    try {
      data = await response.json();
    } catch (cause) {
      throw new Error('Cannot read boards.json as JSON.', { cause });
    }
    if (!validPages(data?.pages)) throw new Error('Invalid page, group or board in boards.json.');
    return data.pages;
  }

  return loadPages().then(loaded => {
    pages = loaded;
    for (const p of pages) p.groups.forEach((g, index) => {
      groups.push(Object.assign(g, { page: p, index }));
      for (const b of g.boards) byName[b.name] = Object.assign(b, { page: p, group: g });
    });
    board.addEventListener('load', wire);
    window.addEventListener('hashchange', render);
    window.addEventListener('resize', layout);
    $('find').addEventListener('input', list);
    $('theme').addEventListener('click', () => {
      preference = theme() === 'dark' ? 'light' : 'dark';
      applyTheme();
      try { localStorage.setItem(themeKey, preference); } catch { /* private mode */ }
    });
    $('back').addEventListener('click', () => history.back());
    $('fwd').addEventListener('click', () => history.forward());

    try {
      const saved = localStorage.getItem(themeKey);
      if (saved === 'dark' || saved === 'light') preference = saved;
    } catch { /* private mode */ }
    systemDark.addEventListener('change', applyTheme);
    applyTheme();
    if (!location.hash) history.replaceState(null, '', '#' + START);
    render();
  }).catch(error => {
    $('title').textContent = error.message;
    console.error(error);
  });
})();
