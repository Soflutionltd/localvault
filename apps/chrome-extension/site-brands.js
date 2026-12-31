// Presentation only. Never use icon aliases to decide where a login can be filled.
globalThis.LocalVaultBrandIcon = (() => {
  const domains = {
    "icons/google.svg": [
      "google.com", "google.fr", "google.co.uk", "google.de", "google.es", "google.it",
      "google.ca", "google.be", "google.ch", "google.com.br", "google.co.in", "google.co.jp",
      "google.com.au", "gmail.com", "googlemail.com", "youtube.com", "android.com",
    ],
    "icons/microsoft.svg": [
      "microsoft.com", "microsoftonline.com", "live.com", "outlook.com", "office.com",
      "office365.com", "xbox.com", "azure.com", "bing.com", "msn.com", "skype.com",
      "onedrive.com", "hotmail.com", "hotmail.fr", "cloud.microsoft",
    ],
  };

  function forHost(hostname) {
    const host = hostname.toLowerCase().replace(/\.$/, "");
    for (const [icon, aliases] of Object.entries(domains)) {
      if (aliases.some(domain => host === domain || host.endsWith("." + domain))) return icon;
    }
    return "";
  }

  function forUrl(raw) {
    if (typeof raw !== "string" || !raw.trim()) return "";
    const value = raw.trim();
    try {
      const url = new URL(/^https?:\/\//i.test(value) ? value : "https://" + value);
      return url.username || url.password ? "" : forHost(url.hostname);
    } catch {
      return "";
    }
  }

  function forLogin(item) {
    const urls = Array.isArray(item.urls) ? item.urls.filter(Boolean) : [];
    // A real site outranks a brand-like title. Never infer a brand from an email.
    if (urls.length) return urls.map(forUrl).find(Boolean) || "";
    if (item.brandIcon === "" || Object.hasOwn(domains, item.brandIcon)) return item.brandIcon;
    const title = String(item.title || "").trim();
    if (/^microsoft(?:\s?(?:online|365))?$/i.test(title)) return "icons/microsoft.svg";
    if (/^(?:google(?:\s+(?:accounts?|workspace|cloud))?|gmail)$/i.test(title)) return "icons/google.svg";
    return forUrl(title) || forUrl(item.sitePage);
  }

  function forCard(item) {
    const network = [item.brand, item.subtitle, item.title].map(value =>
      globalThis.LocalVaultDetect.cardNetwork(String(value || "").split(/[•·*]/)[0])).find(Boolean);
    if (!network) return null;
    const badge = document.createElement("span");
    badge.setAttribute("role", "img");
    badge.setAttribute("aria-label", network);
    badge.style.cssText = "display:grid;place-items:center;width:32px;height:24px;border-radius:5px;background:white;color:#16378e;font:italic 900 10px Arial;box-shadow:0 0 0 1px #8883";
    if (network === "Mastercard" || network === "Maestro") {
      for (const [offset, color] of [[-5, "#eb001b"], [5, network === "Maestro" ? "#0099df" : "#f79e1b"]]) {
        const disc = document.createElement("span");
        disc.style.cssText = `grid-area:1/1;width:17px;height:17px;border-radius:50%;background:${color};transform:translateX(${offset}px);opacity:.92`;
        badge.append(disc);
      }
    } else {
      badge.textContent = ({Discover:"DISC", UnionPay:"UP", "Diners Club":"DC"})[network] || network.toUpperCase();
      badge.title = network;
      if (network === "Amex") badge.style.cssText += ";background:#1674bc;color:white";
    }
    return badge;
  }

  return { forHost, forLogin, forCard };
})();
