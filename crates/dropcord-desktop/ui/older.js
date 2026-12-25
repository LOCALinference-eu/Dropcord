// Bubliny a dialogy pro starší prohlížeče v systému, hlavně macOS 11 až 13. Novější mají vlastní.

const root = document.documentElement;
const native = "showPopover" in HTMLElement.prototype;

export const popoverOpen = (element) => element.isConnected && element.matches(native ? ":popover-open" : ".open");

if (!native) {
  root.classList.add("no-popover");
  let before;
  const hideAll = (except) => {
    for (const element of document.querySelectorAll("[popover].open")) if (!element.contains(except)) element.hidePopover();
  };
  HTMLElement.prototype.showPopover = function () {
    hideAll(null);
    before = document.activeElement;
    this.classList.add("open");
  };
  HTMLElement.prototype.hidePopover = function () {
    this.classList.remove("open");
    if (this.contains(document.activeElement)) before?.focus();
  };
  document.addEventListener("pointerdown", (event) => hideAll(event.target));
  // Dřív než dialog, aby Escape zavřel jen bublinu v něm.
  addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !document.querySelector("[popover].open")) return;
    event.stopImmediatePropagation();
    event.preventDefault();
    hideAll(null);
  }, true);
}

const dialog = document.getElementById("dialog");
if (!dialog.showModal) {
  root.classList.add("no-dialog");
  dialog.setAttribute("role", "dialog");
  dialog.setAttribute("aria-modal", "true");
  const backdrop = document.createElement("div");
  backdrop.className = "backdrop";
  dialog.after(backdrop);
  const reachable = () => [...dialog.querySelectorAll("input, select, textarea, button")].filter((item) => !item.disabled && item.offsetParent);
  let before;
  Object.defineProperty(dialog, "open", { get: () => dialog.hasAttribute("open") });
  dialog.showModal = () => {
    before = document.activeElement;
    dialog.setAttribute("open", "");
    reachable()[0]?.focus();
  };
  dialog.close = () => {
    if (!dialog.open) return;
    dialog.removeAttribute("open");
    before?.focus();
    setTimeout(() => dialog.dispatchEvent(new Event("close")));
  };
  addEventListener("keydown", (event) => {
    if (!dialog.open) return;
    if (event.key === "Escape") dialog.close();
    if (event.key !== "Tab") return;
    const items = reachable();
    const next = items.indexOf(document.activeElement) + (event.shiftKey ? -1 : 1);
    if (items[next] && next !== 0) return;
    event.preventDefault();
    items[(next + items.length) % items.length]?.focus();
  });
}
