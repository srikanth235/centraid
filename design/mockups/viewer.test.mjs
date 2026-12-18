import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';

const source = await readFile(new URL('viewer.js', import.meta.url), 'utf8');
const boards = await readFile(new URL('boards.json', import.meta.url), 'utf8');

async function openViewer(fetch, { dark = false, saved = null } = {}) {
  const elements = new Map();
  const document = {
    documentElement: { dataset: {} },
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, Object.assign(new EventTarget(), {
        dataset: {}, value: '', style: {}, setAttribute() {}, removeAttribute() {},
        querySelector() { return null; }, querySelectorAll() { return []; },
      }));
      return elements.get(id);
    },
  };
  const board = document.getElementById('board');
  board.contentWindow = { location: { replace(url) { board.url = url; } } };
  const system = Object.assign(new EventTarget(), { matches: dark });
  const window = Object.assign(new EventTarget(), { matchMedia: () => system });
  const location = { hash: '#HomeWidgets' };
  const localStorage = { getItem: () => saved, setItem: (_, value) => { saved = value; } };
  await runInNewContext(source, { document, fetch, window, location, localStorage, console: { error() {} } });
  return {
    title: document.getElementById('title').textContent, url: board.url,
    system, localStorage, document,
    go(hash) { location.hash = hash; window.dispatchEvent(new Event('hashchange')); },
    load(width, height, ready = Promise.resolve()) {
      board.contentDocument = Object.assign(new EventTarget(), {
        URL: 'https://example.test/' + board.url, documentElement: { dataset: {} },
        fonts: { ready }, getElementById: () => ({}),
        querySelector: () => ({ offsetWidth: width, offsetHeight: height, scrollHeight: height }),
      });
      board.dispatchEvent(new Event('load'));
    },
  };
}

test('the committed catalogue opens the start board', async () => {
  const result = await openViewer(async () => new Response(boards));
  assert.equal(result.url, 'HomeWidgets.dc.html');
});

test('a network failure, HTTP error and invalid JSON have distinct messages', async () => {
  assert.match((await openViewer(async () => { throw new TypeError(); })).title, /Cannot reach/);
  assert.match((await openViewer(async () => new Response('', { status: 404 }))).title, /HTTP 404/);
  assert.match((await openViewer(async () => new Response('{'))).title, /as JSON/);
});

test('invalid nested data cannot open a frame', async () => {
  for (const corrupt of [
    page => { page.groups = []; },
    page => { page.groups[0].boards = null; },
    page => { page.groups[0].boards[0].name = '../outside'; },
    page => { page.groups[0].boards[0].title = 3; },
  ]) {
    const data = JSON.parse(boards);
    corrupt(data.pages[0]);
    const result = await openViewer(async () => Response.json(data));
    assert.match(result.title, /Invalid page/);
    assert.equal(result.url, undefined);
  }
});

test('late fonts and group navigation cannot leave the wrong board size', async () => {
  const viewer = await openViewer(async () => new Response(boards));
  const size = viewer.document.getElementById('size');
  const fonts = Promise.withResolvers();
  viewer.load(390, 844, fonts.promise);
  viewer.go('#AndroidChat');
  viewer.load(412, 915);
  fonts.resolve();
  await fonts.promise;
  assert.equal(size.textContent, '412 × 915');
  viewer.go('#group/rules/0');
  assert.match(size.textContent, /boards$/);
  viewer.go('#AndroidChat');
  assert.equal(size.textContent, '');
  viewer.load(412, 915);
  assert.equal(size.textContent, '412 × 915');
});

test('system theme follows changes until an explicit choice', async () => {
  const { document, system, localStorage } = await openViewer(
    async () => new Response(boards), { dark: true, saved: 'unknown' },
  );
  assert.equal(document.documentElement.dataset.theme, 'dark');
  assert.equal(localStorage.getItem(), 'unknown');
  system.matches = false;
  system.dispatchEvent(new Event('change'));
  assert.equal(document.documentElement.dataset.theme, 'light');
  document.getElementById('theme').dispatchEvent(new Event('click'));
  assert.equal(localStorage.getItem(), 'dark');
  system.dispatchEvent(new Event('change'));
  assert.equal(document.documentElement.dataset.theme, 'dark');
});
