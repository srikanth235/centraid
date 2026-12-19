// Inherit the viewer's theme before the board's stylesheet loads. Staged
// renders set their own theme and cross-origin frames have no frameElement.
(() => {
  const root = document.documentElement;
  const theme = window.frameElement?.ownerDocument.documentElement.dataset.theme;
  if (!root.hasAttribute('data-theme') && (theme === 'dark' || theme === 'light')) {
    root.dataset.theme = theme;
  }
})();
