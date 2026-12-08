(function (root, factory) {
  const api = factory();
  if (typeof module !== "undefined" && module.exports) {
    module.exports = api;
  }
  root.LocalVaultDetect = api;
})(typeof globalThis !== "undefined" ? globalThis : this, function () {
  const SUBMIT_LABELS = ["suivant", "next", "continuer", "continue", "connexion", "sign in", "log in", "se connecter"];
  const PENDING_MS = 45000;

  function classifyField(field) {
    const type = (field.type || "").toLowerCase();
    const auto = (field.autocomplete || "").toLowerCase();
    const blob = [field.name, field.id, field.placeholder, field.label, field.autocomplete].join(" ").toLowerCase();
    if (type === "hidden" || type === "submit" || type === "button") return "ignore";
    if (type === "password" || auto.includes("password")) return "password";
    if (auto === "one-time-code" || auto === "otp") return "totp";
    if (/otp|totp|2fa|mfa|one-time|code de vérification|code de verification/.test(blob) && (field.maxLength === undefined || field.maxLength <= 8)) {
      return "totp";
    }
    if (type === "email" || auto.includes("username") || auto.includes("email") || /user|email|login|identifiant|courriel/.test(blob)) {
      return "username";
    }
    return "ignore";
  }

  function pickFields(fields) {
    const chosen = { username: null, password: null, totp: null };
    for (const field of fields) {
      const kind = classifyField(field);
      if (kind !== "ignore" && !chosen[kind]) chosen[kind] = field;
    }
    return chosen;
  }

  function parseRules(text) {
    return text
      .split("\n")
      .map((line) => line.trim().split(/\s+/)[0])
      .filter((line) => line && !line.startsWith("//") && !line.startsWith("!"));
  }

  function exceptionRules(text) {
    return text
      .split("\n")
      .map((line) => line.trim())
      .filter((line) => line.startsWith("!"))
      .map((line) => line.slice(1).split(/\s+/)[0]);
  }

  function labelsMatch(hostLabels, ruleLabels) {
    if (ruleLabels.length > hostLabels.length) return false;
    for (let index = 0; index < ruleLabels.length; index += 1) {
      const ruleLabel = ruleLabels[ruleLabels.length - 1 - index];
      const hostLabel = hostLabels[hostLabels.length - 1 - index];
      if (ruleLabel !== "*" && ruleLabel !== hostLabel) return false;
    }
    return true;
  }

  function registrableDomain(hostname, rulesText) {
    const host = String(hostname || "").toLowerCase().replace(/\.$/, "");
    if (!host || host.includes(" ") || !host.includes(".")) return host;
    const hostLabels = host.split(".");
    const exceptions = exceptionRules(rulesText).filter((rule) => labelsMatch(hostLabels, rule.split(".")));
    if (exceptions.length) {
      const exception = exceptions.sort((left, right) => right.length - left.length)[0];
      const suffix = exception.split(".").slice(1).join(".");
      return leftOf(hostLabels, suffix);
    }
    let best = "*";
    for (const rule of parseRules(rulesText)) {
      const ruleLabels = rule.split(".");
      if (labelsMatch(hostLabels, ruleLabels) && ruleLabels.length >= best.split(".").length) best = rule;
    }
    const matched = best === "*"
      ? hostLabels[hostLabels.length - 1]
      : hostLabels.slice(-best.split(".").length).join(".");
    if (host === matched) return host;
    return leftOf(hostLabels, matched);
  }

  function leftOf(hostLabels, suffix) {
    const count = suffix ? suffix.split(".").length + 1 : 2;
    return hostLabels.slice(-count).join(".");
  }

  function isSignup(text) {
    return /sign[\s-]?up|signup|register|create an account|créer un compte|creer un compte|inscription|s'inscrire/.test(String(text || "").toLowerCase());
  }

  function hasCaptcha(text) {
    return /captcha|g-recaptcha|h-captcha|cf-turnstile|recaptcha|hcaptcha/.test(String(text || "").toLowerCase());
  }

  function isSubmitLabel(text) {
    const value = String(text || "").trim().toLowerCase();
    return SUBMIT_LABELS.some((label) => value === label || value.startsWith(`${label} `));
  }

  function shouldAutoSubmit(context) {
    if (!context || context.enabled === false) return false;
    if (context.signup || context.captcha || context.emptyRequired) return false;
    return true;
  }

  function inCrossOriginFrame(accessThrew, pageOrigin, parentOrigin) {
    if (accessThrew) return true;
    if (!parentOrigin) return false;
    return pageOrigin !== parentOrigin;
  }

  function remember(itemId, now) {
    return { itemId, until: now + PENDING_MS };
  }

  function readRemembered(pending, now) {
    if (!pending || now > pending.until) return null;
    return pending.itemId;
  }

  return {
    PENDING_MS,
    classifyField,
    pickFields,
    registrableDomain,
    isSignup,
    hasCaptcha,
    isSubmitLabel,
    shouldAutoSubmit,
    inCrossOriginFrame,
    remember,
    readRemembered,
  };
});
