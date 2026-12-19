// Keep the drawer and save prompt visually identical, including vaults without custom metadata.
globalThis.LocalVaultVaults = (() => {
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

  function colorForAccount(colorName) {
    if (/^#[0-9a-f]{6}$/i.test(colorName)) return colorName;
    return ACCOUNT_PALETTE[String(colorName || "").toLowerCase()] || "#2563eb";
  }

  function iconForVault(vault) {
    const { names, defaults } = LocalVaultArt;
    const slug = typeof vault?.icon === "string" && vault.icon.startsWith("fluent:") && vault.icon.slice(7);
    if (names.has(slug)) return slug;
    if (vault?.kind === "personal") return "shield";
    // Older desktop bridges send only the vault id. Match the desktop's FNV-1a fallback.
    const key = String(vault?.id || "");
    let hash = 2166136261;
    for (let i = 0; i < key.length; i++) hash = Math.imul(hash ^ key.charCodeAt(i), 16777619);
    return defaults[(hash >>> 0) % defaults.length];
  }

  function vaultImage(vault, size = 20) {
    const image = document.createElement("img");
    image.alt = "";
    image.width = image.height = size;
    image.style.flex = "none";
    image.src = chrome.runtime.getURL("icons/vaults/" + iconForVault(vault) + ".webp");
    return image;
  }

  function withVaultImage(select, vaults) {
    const row = document.createElement("div");
    row.style.cssText = "display:flex;align-items:center;gap:8px";
    select.style.minWidth = "0";
    const badge = document.createElement("span");
    badge.style.display = "flex";
    row.append(badge, select);
    const refresh = () => {
      const current = vaults[select.selectedIndex];
      badge.replaceChildren(...(current ? [vaultImage(current)] : []));
    };
    refresh();
    select.addEventListener("change", refresh);
    return row;
  }

  return { colorForAccount, vaultImage, withVaultImage, paths: SVG_PATHS };
})();
