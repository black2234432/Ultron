// Lets the unchanged dashboard (app/ui) talk to the Rust core: every `window.pywebview.api.name(...)`
// becomes Tauri's `call` command with the method name and its arguments.
(() => {
  if (window !== window.top) return;
  const invoke = (method, args) => window.__TAURI_INTERNALS__.invoke("call", { method, args });
  const api = new Proxy({}, {
    get: (_, name) => (typeof name === "string" && name !== "then") ? (...args) => invoke(name, args) : undefined,
  });
  window.pywebview = { api };
  const ready = () => window.dispatchEvent(new Event("pywebviewready"));
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", ready);
  else ready();
})();
