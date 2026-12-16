// Keep the drawer and save prompt visually identical, including vaults without custom metadata.
globalThis.LocalVaultVaults = (() => {
  const SVG_NS = "http://www.w3.org/2000/svg";
  const SVG_PATHS = {
    vault: [
      ["rect", { x: "3", y: "4", width: "18", height: "16", rx: "3" }],
      ["circle", { cx: "12", cy: "12", r: "3.5" }],
      ["line", { x1: "12", y1: "8.5", x2: "12", y2: "12" }],
    ],
    user: [
      ["circle", { cx: "12", cy: "8", r: "3.5" }],
      ["path", { d: "M5.5 20a6.5 6.5 0 0 1 13 0" }],
    ],
    users: [
      ["circle", { cx: "9", cy: "8.5", r: "3" }],
      ["path", { d: "M3.5 19.5a5.5 5.5 0 0 1 11 0" }],
      ["circle", { cx: "16.5", cy: "9.5", r: "2.2" }],
      ["path", { d: "M16 14.5a4.5 4.5 0 0 1 4.5 4.5" }],
    ],
    shield: [
      ["path", { d: "M12 3 5 6v6c0 4.5 3 7.7 7 9 4-1.3 7-4.5 7-9V6l-7-3Z" }],
    ],
    globe: [
      ["circle", { cx: "12", cy: "12", r: "8.5" }],
      ["line", { x1: "3.5", y1: "12", x2: "20.5", y2: "12" }],
      ["path", { d: "M12 3.5a12.5 12.5 0 0 1 0 17M12 3.5a12.5 12.5 0 0 0 0 17" }],
    ],
    briefcase: [
      ["rect", { x: "3", y: "7", width: "18", height: "13", rx: "2.5" }],
      ["path", { d: "M9 7V5.5A1.5 1.5 0 0 1 10.5 4h3A1.5 1.5 0 0 1 15 5.5V7" }],
    ],
    home: [
      ["path", { d: "M3.5 11.5 12 4.5l8.5 7" }],
      ["path", { d: "M6 10v9.5h12V10" }],
    ],
  };
  function svgIcon(name, size = 16) {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("width", String(size));
    svg.setAttribute("height", String(size));
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("fill", "none");
    svg.setAttribute("stroke", "currentColor");
    svg.setAttribute("stroke-width", "1.9");
    svg.setAttribute("stroke-linecap", "round");
    svg.setAttribute("stroke-linejoin", "round");
    svg.setAttribute("aria-hidden", "true");
    for (const [tag, attrs] of SVG_PATHS[name] || []) {
      const child = document.createElementNS(SVG_NS, tag);
      for (const [k, v] of Object.entries(attrs)) child.setAttribute(k, v);
      svg.append(child);
    }
    return svg;
  }

  const ACCOUNT_PALETTE = {
    blue: "#2563eb",
    indigo: "#4f46e5",
    purple: "#7c3aed",
    pink: "#db2777",
    red: "#dc2626",
    orange: "#d97706",
    amber: "#b45309",
    green: "#16a34a",
    teal: "#0d9488",
    cyan: "#0891b2",
    slate: "#475569",
  };

  const VAULT_SWATCHES = ["#64748b", "#c26d1f", "#3b82f6", "#0d9488", "#b45309", "#db2777", "#6366f1", "#16a34a"];
  const VAULT_ICONS = ["users", "shield", "globe", "briefcase", "home", "vault"];

  function colorForAccount(colorName) {
    if (/^#[0-9a-f]{6}$/i.test(colorName)) return colorName;
    return ACCOUNT_PALETTE[String(colorName || "").toLowerCase()] || "#2563eb";
  }

  function hashVaultKey(vault) {
    const key = String(vault?.id || vault?.name || "");
    let hash = 0;
    for (let i = 0; i < key.length; i += 1) {
      hash = (hash * 31 + key.charCodeAt(i)) >>> 0;
    }
    return hash;
  }

  function colorForVault(vault) {
    if (!vault) return "#64748b";
    if (/^#[0-9a-f]{6}$/i.test(vault.color)) return vault.color;
    if (vault.kind === "personal") return "#9ca3af";
    return VAULT_SWATCHES[hashVaultKey(vault) % VAULT_SWATCHES.length];
  }

  function iconForVault(vault) {
    if (!vault) return "vault";
    if (Object.hasOwn(SVG_PATHS, vault.icon)) return vault.icon;
    if (vault.kind === "personal") return "user";
    return VAULT_ICONS[hashVaultKey(vault) % VAULT_ICONS.length];
  }

  return { colorForAccount, colorForVault, iconForVault, svgIcon, paths: SVG_PATHS };
})();
