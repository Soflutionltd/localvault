/**
 * Molecular modal backdrop + header shell with deduplication by id.
 */
import { ICONS, el, icon } from "../atoms/dom.js";

/**
 * @param {{ id: string, title?: string, onClose?: () => void }} options
 */
export function createModalShell({ id, title = "", onClose }) {
  const existing = document.getElementById(id);
  if (existing) existing.remove();

  const backdrop = el("div", "", "modal-backdrop");
  backdrop.id = id;

  const close = () => {
    backdrop.remove();
    if (onClose) onClose();
  };

  backdrop.addEventListener("click", (event) => {
    if (event.target === backdrop) close();
  });

  const modal = el("div", "", "modal");

  /** @param {string} headingText */
  const buildHeader = (headingText) => {
    const head = el("div", "", "modal-header");
    head.append(el("h2", headingText));
    const closeBtn = el("button", "", "btn-icon");
    closeBtn.type = "button";
    closeBtn.setAttribute("aria-label", "Fermer");
    closeBtn.append(icon(ICONS.close, 16));
    closeBtn.addEventListener("click", close);
    head.append(closeBtn);
    return head;
  };

  const body = el("div", "", "modal-body");
  if (title) {
    modal.append(buildHeader(title), body);
  }

  backdrop.append(modal);
  return { backdrop, modal, body, buildHeader, close };
}
