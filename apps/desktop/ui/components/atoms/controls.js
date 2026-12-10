/**
 * Atomic UI controls: switches and buttons.
 */
import { el, icon } from "./dom.js";

/**
 * @param {string} title
 * @param {string} description
 * @param {boolean} checked
 * @param {{ iconPath?: string, plain?: boolean }} [options]
 */
export function createSwitchRow(title, description, checked, options = {}) {
  const label = document.createElement("label");
  label.className = options.plain ? "switch-row switch-row-plain" : "switch-row";
  const copy = el("div", "", "switch-copy");
  if (options.iconPath) {
    const iconWrap = el("span", "", "switch-icon");
    iconWrap.append(icon(options.iconPath, 20));
    copy.append(iconWrap);
  }
  const text = el("div", "", "switch-text");
  text.append(el("span", title, "switch-title"));
  if (description) text.append(el("span", description, "switch-desc"));
  copy.append(text);

  const toggle = el("span", "", "switch");
  const input = document.createElement("input");
  input.type = "checkbox";
  input.checked = checked;
  const track = el("span", "", "switch-track");
  toggle.append(input, track);
  label.append(copy, toggle);
  return { row: label, input };
}

/**
 * @param {string} label
 * @param {string} className
 * @param {(event: MouseEvent) => void | Promise<void>} onClick
 * @returns {HTMLButtonElement}
 */
export function createButton(label, className, onClick) {
  const btn = el("button", label, className);
  btn.type = "button";
  btn.addEventListener("click", (event) => {
    void onClick(event);
  });
  return btn;
}
