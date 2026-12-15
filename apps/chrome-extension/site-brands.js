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

  return { forHost, forLogin };
})();
