import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';

const source = await readFile(new URL('viewer.js', import.meta.url), 'utf8');
const boards = await readFile(new URL('boards.json', import.meta.url), 'utf8');

async function openViewer(fetch) {
  const elements = new Map();
  const document = {
    documentElement: { dataset: {} },
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, {
        dataset: {}, value: '', addEventListener() {}, setAttribute() {},
        querySelector() { return null; }, querySelectorAll() { return []; },
      });
      return elements.get(id);
    },
  };
  const board = document.getElementById('board');
  board.contentWindow = { location: { replace(url) { board.url = url; } } };
  await runInNewContext(source, {
    document, fetch, window: { addEventListener() {} }, location: { hash: '#HomeWidgets' },
    console: { error() {} },
  });
  return { title: document.getElementById('title').textContent, url: board.url };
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
