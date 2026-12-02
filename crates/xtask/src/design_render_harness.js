(async () => {
  const boards = JSON.parse(document.getElementById('boards').textContent);
  const results = {};
  for (const board of boards) {
    results[board.name] = await new Promise((resolve) => {
      const frame = document.createElement('iframe');
      frame.style.cssText = 'position:fixed;left:0;top:0;border:0;width:' + board.w + 'px;height:' + board.h + 'px';
      const done = (verdict) => {
        window.removeEventListener('message', onMessage);
        clearTimeout(timer);
        frame.remove();
        resolve(verdict);
      };
      const onMessage = (event) => {
        if (event.source === frame.contentWindow && event.data && event.data.boardCheck) done(event.data.boardCheck);
      };
      const timer = setTimeout(() => done({ findings: ['did not finish loading'] }), 20000);
      window.addEventListener('message', onMessage);
      frame.src = board.url;
      document.body.appendChild(frame);
    });
  }
  const pre = document.createElement('pre');
  pre.id = '__board_check';
  pre.textContent = JSON.stringify(results);
  document.body.appendChild(pre);
})();
