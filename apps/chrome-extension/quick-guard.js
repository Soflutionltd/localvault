// Capture before page listeners. A closed shadow root alone still exposes
// composed keyboard, clipboard and input events to the host document.
(() => {
  const handlers = new WeakMap();
  globalThis.localVaultQuickGuard = (host, input, onInput, onKey) => {
    handlers.set(input, {onInput, onKey});
    handlers.set(host, input.getRootNode());
  };
  const capture = event => {
    const root = handlers.get(event.target);
    const input = root?.activeElement;
    const actions = handlers.get(input);
    if (!actions) return;
    event.stopImmediatePropagation();
    if (!event.isTrusted) return;
    if (event.type === "input") actions.onInput();
    if (event.type === "keydown") actions.onKey(event);
  };
  for (const type of ["keydown", "keyup", "keypress", "beforeinput", "input", "paste",
    "copy", "cut", "compositionstart", "compositionupdate", "compositionend"]) {
    window.addEventListener(type, capture, true);
  }
})();
