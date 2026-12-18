# JavaScript by runtime

Start from the entry point and its caller. The [site scripts](../../../../../package.json) use Bun to run commands and Node to execute the build modules. Browser scripts have a separate runtime. Keep the repository’s dependency-free setup.

## Node build and smoke scripts

- Use native [ES modules](https://nodejs.org/download/release/v24.4.1/docs/api/esm.html), explicit file extensions on relative imports and `node:` specifiers for built-ins. Resolve module-owned resources relative to `import.meta.url`. Preserve any documented working directory for command input.
- Await [filesystem operations](https://nodejs.org/download/release/v24.4.1/docs/api/fs.html) in dependency order. Never issue overlapping writes to the same target. Restrict replacement to the intended generated directory and verify the assembled files, links and headers.
- For [child processes](https://nodejs.org/download/release/v24.4.1/docs/api/child_process.html), pass an executable and separate arguments with shell expansion disabled. Handle both launch failure and nonzero exit. Propagate failure to the caller without printing credentials.

## Browser code

- Prefer native controls and event listeners. Keep keyboard access, focus, reduced motion and theme selection usable. Derive state from one owner and keep event handling separate from rendering.
- Validate data and allowed URL schemes before use. Insert plain strings with [textContent](https://developer.mozilla.org/en-US/docs/Web/API/Node/textContent) on a text container. Assigning it replaces the element’s children. Keep untrusted values out of HTML markup.
- When using [Fetch](https://developer.mozilla.org/en-US/docs/Web/API/Fetch_API/Using_Fetch), check HTTP status and validate the response shape. Cancel obsolete requests or discard stale results before updating the view.
- Reproduce performance issues in the relevant runtime. Profile Node for build work or the browser for scripting, layout and paint. Compare the same input before and after and keep traces private.
