/**
 * Molecular layout rows & setting section cards.
 */
import { el } from "../atoms/dom.js";

/**
 * @param {{ title: string, subtitle?: string, actions?: HTMLElement[] }} props
 * @returns {HTMLDivElement}
 */
export function createRecoveryRow({ title, subtitle, actions = [] }) {
  const row = el("div", "", "recovery-row");
  const meta = el("div", "", "recovery-row-meta");
  meta.append(el("strong", title));
  if (subtitle) {
    meta.append(el("span", subtitle, "sec-note"));
  }
  row.append(meta);
  if (actions.length === 1) {
    row.append(actions[0]);
  } else if (actions.length > 1) {
    const group = el("div", "", "actions-row");
    group.append(...actions);
    row.append(group);
  }
  return row;
}

/**
 * @param {{ title: string, description?: string }} props
 * @returns {HTMLDivElement}
 */
export function createSettingGroup({ title, description }) {
  const group = el("div", "", "setting-group");
  group.append(el("h3", title));
  if (description) {
    group.append(el("p", description, "sec-note"));
  }
  return group;
}
