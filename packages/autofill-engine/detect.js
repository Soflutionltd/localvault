(function (root, factory) {
  const api = factory();
  if (typeof module !== "undefined" && module.exports) {
    module.exports = api;
  }
  root.LocalVaultDetect = api;
})(typeof globalThis !== "undefined" ? globalThis : this, function () {
  const SUBMIT_LABELS = [
    "suivant",
    "next",
    "continuer",
    "continue",
    "connexion",
    "me connecter",
    "je me connecte",
    "s'identifier",
    "sign in",
    "log in",
    "login",
    "se connecter",
  ];
  const PENDING_MS = 45000;

  const IGNORED_TYPES = new Set([
    "hidden",
    "submit",
    "button",
    "reset",
    "image",
    "file",
    "checkbox",
    "radio",
    "range",
    "color",
    "search",
  ]);

  const PAYMENT_KINDS = new Set([
    "cc-name",
    "cc-type",
    "cc-number",
    "cc-exp",
    "cc-exp-month",
    "cc-exp-year",
    "cc-csc",
  ]);

  const IDENTITY_KINDS = new Set([
    "given-name",
    "usage-name",
    "family-name",
    "full-name",
    "tel",
    "organization",
    "street-address",
    "address-line2",
    "postal-code",
    "city",
    "state",
    "country",
    "bday",
    "bday-day",
    "bday-month",
    "bday-year",
  ]);

  const MONTH_NAMES = [
    ["01", "1", "jan", "janvier", "january"],
    ["02", "2", "fev", "fév", "feb", "fevrier", "février", "february"],
    ["03", "3", "mar", "mars", "march"],
    ["04", "4", "avr", "apr", "avril", "april"],
    ["05", "5", "mai", "may"],
    ["06", "6", "juin", "jun", "june"],
    ["07", "7", "juil", "jul", "juillet", "july"],
    ["08", "8", "aou", "aoû", "aug", "aout", "août", "august"],
    ["09", "9", "sep", "sept", "septembre", "september"],
    ["10", "oct", "octobre", "october"],
    ["11", "nov", "novembre", "november"],
    ["12", "dec", "déc", "decembre", "décembre", "december"],
  ];

  const COUNTRY_ALIASES = {
    FR: ["fr", "fra", "france"],
    BE: ["be", "bel", "belgique", "belgium"],
    CH: ["ch", "che", "suisse", "switzerland"],
    LU: ["lu", "lux", "luxembourg"],
    CA: ["ca", "can", "canada"],
    GB: ["gb", "uk", "gbr", "royaume-uni", "royaume uni", "united kingdom", "great britain"],
    US: ["us", "usa", "etats-unis", "états-unis", "united states", "united states of america"],
    DE: ["de", "deu", "allemagne", "germany", "deutschland"],
    ES: ["es", "esp", "espagne", "spain", "espana", "españa"],
    IT: ["it", "ita", "italie", "italy", "italia"],
    PT: ["pt", "prt", "portugal"],
    NL: ["nl", "nld", "pays-bas", "pays bas", "netherlands"],
    IE: ["ie", "irl", "irlande", "ireland"],
    MC: ["mc", "mco", "monaco"],
  };

  const MEMORABLE_WORDS = [
    "alpin", "ambre", "ancre", "atlas", "azur", "balise", "bambou", "barque",
    "boussole", "brise", "cabane", "cactus", "calme", "canope", "cascade", "cedre",
    "cercle", "chenal", "citron", "clarte", "colline", "comete", "corail", "cosmos",
    "crique", "cristal", "dune", "eclipse", "ecume", "elan", "emeraude", "equinoxe",
    "escale", "etoile", "falaise", "faucon", "fjord", "flamme", "flocon", "foret",
    "galet", "glacier", "granit", "grive", "harpe", "horizon", "ilot", "iris",
    "ivoire", "jade", "jasmin", "lagune", "lanterne", "laurier", "lavande", "lichen",
    "lilas", "lotus", "lune", "lynx", "maquis", "maree", "melodie", "menthe",
    "mistral", "mousse", "myrte", "nebula", "nectar", "nuage", "oasis", "ocean",
    "olivier", "ombre", "opale", "orage", "orchidee", "orion", "palmier", "papillon",
    "parfum", "perle", "phare", "pierre", "pin", "plaine", "plume", "polaire",
    "prairie", "quartz", "radeau", "rayon", "recif", "reflet", "renard", "rivage",
    "riviere", "roche", "rosace", "sable", "safran", "saphir", "saule", "seisme",
    "sentier", "serene", "silex", "silhou", "soleil", "sommet", "source", "stella",
    "tilleul", "torren", "trident", "tundra", "vallee", "vague", "velours", "verger",
    "zephyr",
  ];

  function stripAccents(value) {
    return String(value || "")
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "");
  }

  function norm(value) {
    return stripAccents(value).toLowerCase().trim();
  }

  function isWebsiteField(field, type, blob) {
    if (type === "password" || type === "email" || type === "tel") return false;
    if (/(^|\b)(e-?mail|courriel|username|user.?name|identifiant)(\b|$)/.test(blob)) return false;
    if (type === "url") return true;
    const inputMode = norm(field.inputMode || field.inputmode || "");
    if (inputMode === "url") return true;
    return (
      /(^|\b)(site web|website|page web|url du site|adresse du site|adresse web|adresse url|site url|lien du site)(\b|$)/.test(
        blob,
      ) || /https?:\/\//.test(blob)
    );
  }

  function buildBlob(field) {
    return norm(
      [
        field.name,
        field.id,
        field.placeholder,
        field.label,
        field.ariaLabel,
        field.autocomplete,
        field.dataTestId,
      ]
        .filter(Boolean)
        .join(" "),
    );
  }

  function isPublicHandle(handle) {
    if (!handle) return false;
    const hints = [handle.placeholder, handle.label, handle.ariaLabel].join(" ");
    return /visible (?:par tous|to (?:all|everyone))|public (?:user ?name|handle)|pseudo public/i.test(hints);
  }

  // An email-only login can use autocomplete="username". Mixed identifiers
  // and public handles must keep their original meaning.
  function asksForEmail(field) {
    if (isPublicHandle(field)) return false;
    const prompt = norm([field.label, field.ariaLabel, field.placeholder].join(" "));
    if (/\b(?:pseudo|nickname|user ?name|handle|identifiant|nom d.utilisateur|phone|telephone|mobile|code|otp|token)\b/.test(prompt)) {
      return false;
    }
    if (/\b(?:e[-‐‑ ]?mail|courriel|adresse mail|adresse electronique)\b/.test(prompt)) return true;
    if (norm(field.inputMode || field.inputmode) === "email") return true;
    return [field.name, field.id].some(hint =>
      /^(?:(?:user|login|account|business|contact)[_-]?)?e[_-]?mail(?:[_-]?address)?$/.test(norm(hint)));
  }

  function parseAutocompleteTokens(autocomplete) {
    return norm(autocomplete)
      .split(/\s+/)
      .filter((t) => t && !t.startsWith("section-") && t !== "shipping" && t !== "billing" && t !== "webauthn");
  }

  // One box of a split code holds a single character, whatever its type or maxlength
  // suggests: it is never a whole code, a phone number, an e-mail or a password.
  function classifyCodeBox(kind, field) {
    if (kind === "totp" || kind === "totp-digit") return "totp-digit";
    return kind !== "ignore" && field.totpModalContext === true ? "totp-digit" : "ignore";
  }

  /**
   * A code the site just sent by SMS, call or e-mail is not one the vault can generate:
   * offering stored 2FA codes there only gets in the way.
   */
  function classifyDetailedField(field) {
    const detected = classifyDetailedFieldIgnoringDelivery(field);
    const kind = field?.codeBox === true ? classifyCodeBox(detected, field) : detected;
    if ((kind === "totp" || kind === "totp-digit") && field.deliveredCodeContext === true) {
      return "ignore";
    }
    return kind;
  }

  // Masked service credentials are not account passwords. Only inspect the
  // field's own hints, never its value or a key mentioned elsewhere on the page.
  function isApiCredentialField(field) {
    if (!field || !["password", "text", ""].includes(norm(field.type || ""))) return false;
    if (/^sk-(?:(?:ant|proj|or-v1|live|test)-)?(?:…|\.{3}|$)/i.test(String(field.placeholder || "").trim())) return true;
    return [field.name, field.id, field.label, field.ariaLabel, field.placeholder, field.dataTestId].some(hint =>
      hint && /\b(?:api\s*(?:key|token|secret)|cle\s*api|(?:access|refresh|bearer)\s*token|client\s*secret|jeton d['’]acces)\b/.test(
        norm(hint).replace(/[_-]+/g, " "),
      ));
  }

  function classifyDetailedFieldIgnoringDelivery(field) {
    if (!field) return "ignore";
    const tag = norm(field.tagName || "input");
    const type = norm(field.type || (tag === "select" ? "select" : "text"));
    if (tag !== "select" && (IGNORED_TYPES.has(type) || isApiCredentialField(field))) return "ignore";

    const tokens = parseAutocompleteTokens(field.autocomplete);
    const autoToken = tokens[tokens.length - 1] || "";
    const blob = buildBlob(field);

    if (isCaptchaField(field, blob)) return "ignore";

    // Explicitly ignore search boxes and promo/coupon inputs
    if (
      /(^|\b)(search|recherche|rechercher|coupon|promo|voucher|gift.?card|discount|referral|honeypot)(\b|$)/.test(
        blob,
      ) &&
      !autoToken.startsWith("cc-") &&
      type !== "password"
    ) {
      return "ignore";
    }

    // 1. Authoritative W3C/WHATWG autocomplete tokens
    switch (autoToken) {
      case "new-password":
        return "new-password";
      case "current-password":
        return "password";
      case "one-time-code":
      case "otp":
        return field.maxLength === 1 ? "totp-digit" : "totp";
      case "username":
        // An email can be the login identifier, but a profile nickname is not an email.
        return type === "email" || (type === "text" && asksForEmail(field)) ? "email" : "username";
      case "email":
        return "email";
      case "cc-name":
      case "cc-given-name":
      case "cc-family-name":
        return "cc-name";
      case "cc-number":
        return "cc-number";
      case "cc-type":
        return "cc-type";
      case "cc-exp":
        return "cc-exp";
      case "cc-exp-month":
        return "cc-exp-month";
      case "cc-exp-year":
        return "cc-exp-year";
      case "cc-csc":
        return "cc-csc";
      case "given-name":
        return "given-name";
      case "family-name":
        return /\bnom d['’ ]usage\b/.test(blob) ? "usage-name" : "family-name";
      case "name":
        return "full-name";
      case "tel":
      case "tel-national":
      case "tel-local":
        return "tel";
      case "organization":
        return "organization";
      case "street-address":
      case "address-line1":
        return "street-address";
      case "address-line2":
      case "address-line3":
        return "address-line2";
      case "postal-code":
        return "postal-code";
      case "address-level2":
        return "city";
      case "address-level1":
        return "state";
      case "country":
      case "country-name":
        return "country";
      case "bday":
        return "bday";
      case "bday-day":
        return "bday-day";
      case "bday-month":
        return "bday-month";
      case "bday-year":
        return "bday-year";
      default:
        break;
    }

    // A site address is not a login, even when the hint mentions a password or 2FA.
    if (isWebsiteField(field, type, blob)) return "ignore";

    if (tag === "select" && /card.?type|card.?brand|type de (?:la )?carte|reseau de (?:la )?carte/.test(blob)) return "cc-type";
    if (type === "password" && /(?:^|[^a-z])(?:cvv2?|cvc2?|csc|cryptogramme|card.?security.?code)(?:[^a-z]|$)/.test(blob)) return "cc-csc";

    // 2. Password fields (must come before generic heuristics)
    if (
      type === "password" ||
      tokens.some((t) => t.includes("password")) ||
      (tag !== "select" &&
        type !== "email" &&
        type !== "tel" &&
        type !== "url" &&
        /(^|\b)mot de passe(\b|$)/.test(blob))
    ) {
      if (/(^|\b)(new|nouveau|repeat|create|creer|choisir|choose)(\b|$)/.test(blob)) {
        return "new-password";
      }
      if (
        /(^|\b)(confirm|confirmer|confirmation)(\b|$)/.test(blob) &&
        field.siblingPasswordCount !== 1
      ) {
        return "new-password";
      }
      return "password";
    }

    // 3. One-time codes / 2FA / TOTP
    if (
      /(^|\b)(otp|totp|2fa|mfa|one.?time|passcode|auth.?code|verification.?code|code de verification|code 2fa|code a usage unique|code a 6 chiffres|6.?digit.?code|six.?digit|authenticator)(\b|$)/.test(
        blob,
      ) ||
      // Names such as "totpPin" or "totp_code" glue the word to another one.
      /(^|\b)totp/.test(blob) ||
      /^0(\s*0){5}$/.test(norm(field.placeholder || ""))
    ) {
      if (field.maxLength === undefined || field.maxLength <= 16) {
        return field.maxLength === 1 ? "totp-digit" : "totp";
      }
    }

    // 4. Credit card fields (Stripe, Adyen, Braintree, PayPal, French & English checkouts)
    if (
      /(card.?num|cardnumber|cc.?num|ccnum|numero de carte|numero carte|pan\b|credit.?card.?number|debit.?card|0000\s*0000\s*0000|1234\s*1234\s*1234|4242)/.test(
        blob,
      )
    ) {
      return "cc-number";
    }
    if (/(^|\b)(cvv|cvc|csc|cvn|security.?code|code de securite|cryptogramme|card.?code)(\b|$)/.test(blob)) {
      return "cc-csc";
    }
    if (
      /(exp.?month|expir\w*.?month|mois d.?expir|mois expir|cc.?exp.?month|card.?month)/.test(blob)
    ) {
      return "cc-exp-month";
    }
    if (
      /(exp.?year|expir\w*.?year|annee d.?expir|annee expir|cc.?exp.?year|card.?year)/.test(blob)
    ) {
      return "cc-exp-year";
    }
    if (
      /(exp.?date|expir\w*|mm\s*\/\s*aa|mm\s*\/\s*yy|mm\s*\/\s*yyyy|valid.?thru|date d.?expiration|cc.?exp)/.test(
        blob,
      )
    ) {
      return "cc-exp";
    }
    if (
      /(card.?holder|cardholder|name on card|nom sur la carte|titulaire de la carte|titulaire|cc.?name|card.?name)/.test(
        blob,
      )
    ) {
      return "cc-name";
    }

    // A signature title can mention both "nom" and "email". Match a single
    // field hint so the editor's presence cannot suppress a contact form.
    if (type === "text" && blob.includes("signature") &&
      [field.label, field.ariaLabel, field.placeholder, field.name, field.id, field.dataTestId].some(hint =>
        hint && /\b(?:nom (?:de (?:la |votre |ma )?)?signature|signature ?name)\b/.test(norm(hint).replace(/[\s_-]+/g, " "))
      )) return "ignore";

    // 5. Email & Username
    if (type === "text" && isPublicHandle(field)) return "username";
    if (type === "email" || /(^|\b)(e-?mail|courriel|adresse mail|adresse email|adresse electronique)(\b|$)/.test(blob)) {
      return "email";
    }
    if (/(^|\b)(user.?name|username|login|identifiant|userid|account.?id|pseudo|nom d.?utilisateur|handle)(\b|$)/.test(blob)) {
      return "username";
    }

    // 6. Identity & address fields (careful ordering so "prenom" never matches "nom")
    if (/\bnom d['’ ]usage\b/.test(blob)) return "usage-name";
    // Match within a single hint, so an id of "nom" and a label of "Prénom"
    // cannot combine into a full-name request across attribute boundaries.
    if (/prenom/.test(blob) && [field.label, field.ariaLabel, field.placeholder, field.name, field.id].some(hint =>
      hint && /\b(?:nom (?:et )?prenom|prenom (?:et )?nom)\b/.test(norm(hint).replace(/[\s&,+/_-]+/g, " "))
    )) {
      return "full-name";
    }
    if (
      /(^|\b)(first.?name|firstname|fname|given.?name|prenom|vorname|nombre)(\b|$)/.test(blob)
    ) {
      return "given-name";
    }
    if (
      /(^|\b)(last.?name|lastname|lname|family.?name|surname|nom de famille|nachname|apellido)(\b|$)/.test(
        blob,
      ) ||
      (/(^|\b)nom(\b|$)/.test(blob) &&
        !/(prenom|utilisateur|user|societe|entreprise|company|carte|card|titulaire|complet|full|ville|rue|voie|lieu.?dit|street|address|adresse|commune|pays|domaine|reseau|app|appli|application|projet|project|produit|product|fichier|file|dossier|folder|groupe|group|equipe|team|evenement|event|marque|brand|boutique|shop|magasin|store|chaine|channel|organisation|organization|association|etablissement|jeu|game|playlist|album|liste|list|modele|template|appareil|device|serveur|server|campagne|campaign|categorie|category|etiquette|label|variable|champ|field)/.test(
          blob,
        ))
    ) {
      return "family-name";
    }
    if (/(^|\b)(full.?name|fullname|nom complet|your name|votre nom|identite)(\b|$)/.test(blob)) {
      return "full-name";
    }
    if (
      // A lone number field in a 2FA screen ("Enter code" under "from your authenticator app") is the code.
      (type === "tel" && field.totpModalContext !== true) ||
      /(^|\b)(phone|tel|telephone|mobile|portable|gsm|cellphone|numero de telephone)(\b|$)/.test(
        blob,
      )
    ) {
      return "tel";
    }
    if (
      /(^|\b)(company|organization|organisation|societe|entreprise|raison sociale|business.?name|employer)(\b|$)/.test(
        blob,
      )
    ) {
      return "organization";
    }
    if (/(^|\b)(city|ville|town|commune|localite|locality|municipality)(\b|$)/.test(blob)) {
      return "city";
    }
    if (
      /(address.?2|address.?line.?2|addr2|complement d.?adresse|batiment|appartement|apt|suite|etage|floor)/.test(
        blob,
      )
    ) {
      return "address-line2";
    }
    if (
      /(postal.?code|post.?code|postcode|zip.?code|zipcode|code postal|\bzip\b|\bcp\b)/.test(blob)
    ) {
      return "postal-code";
    }
    if (
      /(street.?address|address.?line.?1|addr1|adresse postale|adresse de livraison|adresse de facturation|numero et rue|nom de voie|lieu.?dit|\bvoie\b|\baddress\b|\badresse\b|\bstreet\b|\brue\b)/.test(
        blob,
      )
    ) {
      return "street-address";
    }
    if (/(^|\b)(state|province|region|departement|county|canton)(\b|$)/.test(blob)) {
      return "state";
    }
    if (/(^|\b)(country|pays|nation)(\b|$)/.test(blob)) {
      return "country";
    }
    if (/(birth.?date|date de naissance|birthday|dob\b)/.test(blob)) {
      if (/(^|\b)(day|jour|dd|jj)(\b|$)/.test(blob)) return "bday-day";
      if (/(^|\b)(month|mois|mm)(\b|$)/.test(blob)) return "bday-month";
      if (/(^|\b)(year|annee|yyyy|aaaa)(\b|$)/.test(blob)) return "bday-year";
      return "bday";
    }
    if (tag === "select" || field.isCombobox) {
      if (/(^|\b)(jour|day|bday.?day|birth.?day)(\b|$)/.test(blob)) return "bday-day";
      if (/(^|\b)(mois|month|bday.?month|birth.?month)(\b|$)/.test(blob)) return "bday-month";
      if (/(^|\b)(annee|year|bday.?year|birth.?year)(\b|$)/.test(blob)) return "bday-year";
    }

    // 7. Short generic "Code" 2FA/OTP fields (only after postal/card/promo/identity rules)
    if (
      tag !== "select" &&
      type !== "email" &&
      type !== "url" &&
      (field.maxLength === undefined || field.maxLength <= 16) &&
      !/(promo|coupon|postal|zip|pays|country|area|dial|tel|phone|card|carte|cvv|cvc|iban|bic|swift|bank|routing|sort|branch|product|sku|article|client|customer|company|org|invite|referral|gift|voucher|discount|captcha|color|colour|hex|source|embed|html|css|js|lang|currency|airport|iata|hs.?code|naf|ape|siret|siren|tva|vat|tax|ein)/.test(
        blob,
      )
    ) {
      const exactShort = [field.label, field.placeholder, field.ariaLabel, field.name, field.id]
        .map((v) => norm(v))
        .filter(Boolean);
      const isShortCodeField =
        exactShort.some((v) => v === "code" || v === "code 2fa" || v === "2fa code") ||
        /(^|\b)(enter code|enter the code|input code|entrez le code|entrer le code|saisir le code|saisissez le code|code de confirmation|confirmation code|code d.?authentification|authentication code|code de l.?application|app code|code de connexion|login code|sign.?in code|code recu|code sms|code email|code temporaire|code unique|code genere|generated code)(\b|$)/.test(
          blob,
        );
      if (isShortCodeField) {
        return field.maxLength === 1 ? "totp-digit" : "totp";
      }
    }

    if (
      field.totpModalContext === true &&
      tag !== "select" &&
      type !== "email" &&
      type !== "url" &&
      type !== "password" &&
      type !== "search" &&
      (field.maxLength === undefined || field.maxLength <= 32)
    ) {
      return field.maxLength === 1 ? "totp-digit" : "totp";
    }

    return "ignore";
  }

  // Backward-compatible classifier returning "username" | "password" | "totp" | "ignore"
  function classifyField(field) {
    const detailed = classifyDetailedField(field);
    if (detailed === "password" || detailed === "new-password") return "password";
    if (detailed === "totp" || detailed === "totp-digit") return "totp";
    if (detailed === "username" || detailed === "email") return "username";
    return "ignore";
  }

  function isPaymentFieldKind(kind) {
    return PAYMENT_KINDS.has(kind);
  }

  function isIdentityFieldKind(kind) {
    return IDENTITY_KINDS.has(kind);
  }

  function detectFieldGroup(detailedKind, allDetailedKinds) {
    if (PAYMENT_KINDS.has(detailedKind)) return "card";
    if (detailedKind === "totp" || detailedKind === "totp-digit") return "totp";
    if (IDENTITY_KINDS.has(detailedKind)) return "identity";
    if (detailedKind === "email") {
      const list = Array.isArray(allDetailedKinds) ? allDetailedKinds : [];
      const hasPassword = list.some((k) => k === "password" || k === "new-password");
      const hasIdentity = list.some((k) => IDENTITY_KINDS.has(k));
      if (hasIdentity && !hasPassword) return "identity";
    }
    if (
      detailedKind === "username" ||
      detailedKind === "email" ||
      detailedKind === "password" ||
      detailedKind === "new-password"
    ) {
      return "login";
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

  function pickStructuredFields(fields) {
    const buckets = {
      login: { username: null, email: null, password: null, newPasswords: [], totp: null, totpDigits: [] },
      identity: {},
      card: {},
    };
    for (const field of fields) {
      const kind = classifyDetailedField(field);
      if (kind === "ignore") continue;
      if (kind === "username") {
        if (!buckets.login.username) buckets.login.username = field;
        if (!buckets.identity.username) buckets.identity.username = field;
      } else if (kind === "email") {
        if (!buckets.login.email) buckets.login.email = field;
        if (!buckets.login.username) buckets.login.username = field;
        if (!buckets.identity.email) buckets.identity.email = field;
      } else if (kind === "password") {
        if (!buckets.login.password) buckets.login.password = field;
      } else if (kind === "new-password") {
        buckets.login.newPasswords.push(field);
        if (!buckets.login.password) buckets.login.password = field;
      } else if (kind === "totp") {
        if (!buckets.login.totp) buckets.login.totp = field;
      } else if (kind === "totp-digit") {
        buckets.login.totpDigits.push(field);
      } else if (PAYMENT_KINDS.has(kind)) {
        if (!buckets.card[kind]) buckets.card[kind] = field;
      } else if (IDENTITY_KINDS.has(kind)) {
        if (!buckets.identity[kind]) buckets.identity[kind] = field;
      }
    }
    return buckets;
  }

  function pickClosestControl(candidates, anchor, preferBelow) {
    if (!Array.isArray(candidates) || !candidates.length) return null;
    if (!anchor || !anchor.rect) return candidates[0];
    const a = anchor.rect;
    const aCx = (a.left + a.right) / 2;
    const aCy = (a.top + a.bottom) / 2;
    let best = candidates[0];
    let bestScore = Infinity;
    for (const c of candidates) {
      if (!c || !c.rect) continue;
      const r = c.rect;
      const rCx = (r.left + r.right) / 2;
      const rCy = (r.top + r.bottom) / 2;
      const dx = Math.abs(rCx - aCx);
      const dy = Math.abs(rCy - aCy);
      const horizontalOverlap = Math.min(r.right, a.right) - Math.max(r.left, a.left);
      const sameColumnPenalty = horizontalOverlap > 0 ? 0 : dx * 2 + 400;
      const wrongDirectionPenalty = preferBelow
        ? r.top >= a.top - 4
          ? 0
          : 500
        : r.bottom <= a.bottom + 4
          ? 0
          : 500;
      const verticalGap = preferBelow
        ? Math.abs(r.top - a.bottom)
        : Math.abs(a.top - r.bottom);
      const score = sameColumnPenalty + wrongDirectionPenalty + verticalGap + dy * 0.25 + dx * 0.5;
      if (score < bestScore) {
        bestScore = score;
        best = c;
      }
    }
    return best;
  }

  function pickLoginPairForField(fields, targetElement) {
    const usernames = [];
    const passwords = [];
    const newPasswords = [];
    const totps = [];
    const totpDigits = [];
    let targetControl = null;
    let targetKind = "ignore";

    for (const field of fields || []) {
      const kind = classifyDetailedField(field);
      const isTarget =
        Boolean(targetElement) && (field.element === targetElement || field === targetElement);
      if (isTarget) {
        targetControl = field;
        targetKind = kind;
      }
      if (kind === "username" || kind === "email") {
        usernames.push(field);
      } else if (kind === "password") {
        passwords.push(field);
      } else if (kind === "new-password") {
        newPasswords.push(field);
        passwords.push(field);
      } else if (kind === "totp") {
        totps.push(field);
      } else if (kind === "totp-digit") {
        totpDigits.push(field);
      }
    }

    let username = null;
    let password = null;

    if (targetControl && (targetKind === "username" || targetKind === "email")) {
      username = targetControl;
      password = pickClosestControl(passwords, targetControl, true);
    } else if (targetControl && (targetKind === "password" || targetKind === "new-password")) {
      password = targetControl;
      username = pickClosestControl(usernames, targetControl, false);
    } else if (targetControl) {
      username = pickClosestControl(usernames, targetControl, false);
      password = pickClosestControl(passwords, targetControl, true);
    } else {
      username = usernames[0] || null;
      password = pickClosestControl(passwords, username, true);
    }

    const totpAnchor = password || username || targetControl;
    const totp = pickClosestControl(totps, totpAnchor, true);

    return {
      username,
      password,
      newPasswords,
      totp,
      totpDigits,
    };
  }

  function findCustomField(fields, patterns, exclude) {
    const list = Array.isArray(fields) ? fields : [];
    const ex = Array.isArray(exclude) ? exclude : [];
    const matchName = (name, exact) => {
      if (ex.some((e) => name.includes(e))) return false;
      return exact ? patterns.includes(name) : patterns.some((p) => name.includes(p));
    };
    const exact = list.find((f) => f && f.value && matchName(norm(f.name), true));
    if (exact) return String(exact.value).trim();
    const partial = list.find((f) => f && f.value && matchName(norm(f.name), false));
    return partial ? String(partial.value).trim() : "";
  }

  function splitCombinedAddress(rawAddress) {
    const cleaned = String(rawAddress || "").trim();
    if (!cleaned) return { street: "", postalCode: "", city: "", country: "" };
    const parts = cleaned
      .split(/[\n,]+/)
      .map((p) => p.trim())
      .filter(Boolean);
    let street = parts[0] || "";
    let postalCode = "";
    let city = "";
    let country = "";

    for (let i = 1; i < parts.length; i += 1) {
      const part = parts[i];
      const ukPostcode = part.match(/^([A-Z]{1,2}\d[A-Z\d]?\s*\d[A-Z]{2}|[A-Z]\d[A-Z]\s?\d[A-Z]\d|\d{4}\s?[A-Z]{2})$/i);
      if (ukPostcode && !postalCode) {
        postalCode = ukPostcode[1].toUpperCase();
        continue;
      }
      const frZipCity = part.match(/^(\d{4,5})\s+(.+)$/);
      if (frZipCity && !postalCode) {
        postalCode = frZipCity[1];
        city = frZipCity[2].trim();
        continue;
      }
      const usStateZip = part.match(/^([A-Z]{2})\s+(\d{5}(?:-\d{4})?)$/);
      if (usStateZip && !postalCode) {
        postalCode = usStateZip[2];
        continue;
      }
      if (/^\d{4,6}$/.test(part) && !postalCode) {
        postalCode = part;
        const previous = parts[i - 1];
        if (i === 2 && /^[\p{L} '-]+$/u.test(previous) &&
            !/\b(hotel|residence|batiment|building|immeuble|villa|apt|suite|etage|rue|avenue|route)\b/.test(norm(previous))) {
          city = previous;
        }
        continue;
      }
      if (i === parts.length - 1 && !country) {
        const lower = norm(part);
        const isKnownCountry = Object.values(COUNTRY_ALIASES).some((list) => list.includes(lower));
        if (isKnownCountry) {
          country = part;
          continue;
        }
      }
      // Only infer a locality from a recognized postal layout.
      const beforePostal = /^(?:[A-Z]{1,2}\d[A-Z\d]?\s*\d[A-Z]{2}|[A-Z]\d[A-Z]\s?\d[A-Z]\d|[A-Z]{2}\s+\d{5}(?:-\d{4})?)$/i;
      if (!city && (beforePostal.test(parts[i + 1]) || /^\d{4}\s?[A-Z]{2}$/i.test(parts[i - 1]))) city = part;
    }
    return { street, postalCode, city, country };
  }

  function parseBirthDate(raw) {
    const cleaned = String(raw || "").trim();
    if (!cleaned) return { day: "", month: "", year: "" };

    // ISO: YYYY-MM-DD or YYYY/MM/DD
    const iso = cleaned.match(/^(\d{4})[-/.](\d{1,2})[-/.](\d{1,2})(?:[T\s].*)?$/);
    if (iso) {
      return {
        year: iso[1],
        month: iso[2].padStart(2, "0"),
        day: iso[3].padStart(2, "0"),
      };
    }

    // European: DD/MM/YYYY, DD-MM-YYYY, DD.MM.YYYY
    const dmy = cleaned.match(/^(\d{1,2})[-/.](\d{1,2})[-/.](\d{4})$/);
    if (dmy) {
      const p1 = parseInt(dmy[1], 10);
      const p2 = parseInt(dmy[2], 10);
      // If second number > 12, assume MM/DD/YYYY
      if (p2 > 12 && p1 <= 12) {
        return {
          year: dmy[3],
          month: String(p1).padStart(2, "0"),
          day: String(p2).padStart(2, "0"),
        };
      }
      return {
        year: dmy[3],
        month: String(p2).padStart(2, "0"),
        day: String(p1).padStart(2, "0"),
      };
    }

    // Unix epoch seconds (e.g. 1PUX birthDate integer)
    if (/^-?\d{7,11}$/.test(cleaned)) {
      const secs = parseInt(cleaned, 10);
      const date = new Date(secs * 1000);
      if (!Number.isNaN(date.getTime())) {
        return {
          year: String(date.getUTCFullYear()),
          month: String(date.getUTCMonth() + 1).padStart(2, "0"),
          day: String(date.getUTCDate()).padStart(2, "0"),
        };
      }
    }

    // Textual FR/EN month: "14 juillet 1992" or "July 14, 1992"
    const normalized = norm(cleaned);
    const yearMatch = normalized.match(/\b(19\d{2}|20\d{2})\b/);
    let monthIdx = -1;
    for (let i = 0; i < MONTH_NAMES.length; i += 1) {
      if (MONTH_NAMES[i].some((alias) => alias.length >= 3 && normalized.includes(alias))) {
        monthIdx = i;
        break;
      }
    }
    if (yearMatch && monthIdx >= 0) {
      const withoutYear = normalized.replace(yearMatch[0], " ");
      const dayMatch = withoutYear.match(/\b([1-9]|[12]\d|3[01])\b/);
      return {
        year: yearMatch[1],
        month: String(monthIdx + 1).padStart(2, "0"),
        day: dayMatch ? dayMatch[1].padStart(2, "0") : "",
      };
    }

    return { day: "", month: "", year: "" };
  }

  function isUsualPasswordField(field) {
    return field?.kind === "password" && /^(mot de passe habituel|usual password)$/.test(norm(field.name));
  }

  // The field's editable label is persisted, so recognize it even after a language change.
  const presetLabels = {
    "First name": ["First name", "Prénom", "Nombre", "Nome", "Vorname", "Nome"],
    "Last name": ["Last name", "Nom", "Apellidos", "Cognome", "Nachname", "Apelido"],
    "Date of birth": ["Date of birth", "Date de naissance", "Fecha de nacimiento", "Data di nascita", "Geburtsdatum", "Data de nascimento"],
    "Phone number": ["Phone number", "Téléphone", "Teléfono", "Telefono", "Telefon", "Telefone"],
    "Street address": ["Street address", "Adresse", "Dirección", "Indirizzo", "Straße und Hausnummer", "Endereço"],
    "Company name": ["Company name", "Raison sociale", "Razón social", "Ragione sociale", "Firmenname", "Denominação social"],
    "SIRET": ["SIRET", "SIRET", "SIRET", "SIRET", "SIRET", "SIRET"],
    "SIREN": ["SIREN", "SIREN", "SIREN", "SIREN", "SIREN", "SIREN"],
    "D-U-N-S": ["D-U-N-S", "D-U-N-S", "D-U-N-S", "D-U-N-S", "D-U-N-S", "D-U-N-S"],
    "VAT number": ["VAT number", "Numéro de TVA intracommunautaire", "Número de IVA", "Partita IVA", "USt-IdNr.", "Número de IVA"],
    "Apple Team ID": ["Apple Team ID", "Identifiant d’équipe Apple", "ID de equipo de Apple", "ID team Apple", "Apple-Team-ID", "ID da equipa Apple"],
    "Username": ["Username", "Identifiant", "Nombre de usuario", "Nome utente", "Benutzername", "Nome de utilizador"],
    "Customer number": ["Customer number", "Numéro client", "Número de cliente", "Numero cliente", "Kundennummer", "Número de cliente"],
    "Date": ["Date", "Date", "Fecha", "Data", "Datum", "Data"],
    "Website": ["Website", "Site web", "Sitio web", "Sito web", "Website", "Site web"],
  };

  function fieldPresets(language) {
    const index = Math.max(0, ["en", "fr", "es", "it", "de", "pt"].indexOf(language));
    return Object.entries(presetLabels).map(([key, labels]) => ({
      key, label: labels[index],
      kind: ({ "Date of birth": "date", Date: "date", Website: "url", "Phone number": "phone" })[key] || "text",
    }));
  }

  const identityLabel = new Map(Object.entries(presetLabels).flatMap(([key, labels]) =>
    labels.map(label => [norm(label), key])));

  function parseIdentityRecord(item) {
    const original = Array.isArray(item?.custom_fields) ? item.custom_fields : [];
    // Resolve localized labels before fuzzy matching (e.g. Apple Team ID is not a username).
    const fields = original.filter(field => field && ["", "text", "email", "date", "phone", "tel"].includes(field.kind || ""))
      .map(field => {
        const name = identityLabel.get(norm(field.name));
        return name ? { ...field, name } : field;
      });
    let firstName = findCustomField(fields, ["prenom", "first name", "given name", "firstname"], []);
    let lastName = findCustomField(
      fields,
      ["nom", "nom de famille", "nom de naissance", "last name", "family name", "surname", "lastname"],
      ["prenom", "first", "utilisateur", "user", "titulaire", "complet", "full", "societe", "entreprise", "usage"],
    );
    const usageName = fields.find(f => f?.kind === "text" && /^nom d['’ ]usage$/.test(norm(f.name)));
    let fullName = findCustomField(fields, ["nom complet", "full name", "fullname"], []);
    if (!fullName && (firstName || lastName)) {
      fullName = [firstName, lastName].filter(Boolean).join(" ").trim();
    } else if (fullName && (!firstName || !lastName)) {
      const parts = fullName.split(/\s+/).filter(Boolean);
      if (!firstName && parts.length) firstName = parts[0];
      if (!lastName && parts.length > 1) lastName = parts.slice(1).join(" ");
    }

    const explicitUsername = findCustomField(
      fields,
      [
        "identifiant / pseudo",
        "identifiant",
        "pseudo",
        "nom d'utilisateur",
        "nom d utilisateur",
        "username",
        "handle",
        "alias",
        "login",
      ],
      ["e-mail", "email", "mail", "client", "api", "fiscale", "siret", "siren"],
    );
    const rawItemUsername = String(item?.username || "").trim();
    // Never use a display name, an alias or a protected field as a contact address.
    const contactAddress = (value) => {
      const address = String(value || "").replace(/^[\s\u200B]+|[\s\u200B]+$/g, "");
      return /^[^\s@\u200B]+@[^\s@\u200B]+$/.test(address) ? address : "";
    };
    const contactFields = fields.filter(f => f && (!f.kind || f.kind === "text" || f.kind === "email") && contactAddress(f.value));
    const emailFromFields = findCustomField(contactFields, ["e-mail", "email", "courriel", "mail", "correo electronico"], []) ||
      contactFields.find(field => field.kind === "email")?.value;
    const email = contactAddress(emailFromFields) || contactAddress(rawItemUsername);
    const username =
      explicitUsername || (!rawItemUsername.includes("@") ? rawItemUsername : "");
    const tel = findCustomField(fields, ["telephone", "phone", "mobile", "portable", "tel"], []);
    const organization = findCustomField(
      fields,
      ["organisation", "organization", "societe", "entreprise", "company"],
      [],
    );
    const rawAddress = findCustomField(
      fields,
      ["adresse", "address", "street", "rue", "adresse postale"],
      ["e-mail", "email", "mail", "complement", "line 2", "line2"],
    );
    const addressLine2 = findCustomField(
      fields,
      ["complement", "adresse 2", "address line 2", "address2", "appartement", "apt", "batiment"],
      [],
    );
    const parsedAddr = splitCombinedAddress(rawAddress);
    const street = parsedAddr.street || rawAddress;
    const postalCode =
      findCustomField(fields, ["code postal", "postal code", "zip", "postcode", "cp"], []) ||
      parsedAddr.postalCode;
    const city =
      findCustomField(fields, ["ville", "city", "commune", "town"], []) || parsedAddr.city;
    const state = findCustomField(fields, ["region", "state", "province", "departement"], []);
    const country =
      findCustomField(fields, ["pays", "country"], []) || parsedAddr.country;
    const bday = findCustomField(fields, ["date de naissance", "birth", "birthday"], []);
    const parsedBday = parseBirthDate(bday);
    // The password this person signs up with, kept on the identity: its secret field named
    // "Mot de passe habituel". Any other secret of the sheet (a PIN, a passport number) is not one.
    // Never trimmed: a password is used as typed.
    const usualPasswordField = original.find(field => isUsualPasswordField(field) && field.value);
    const password = usualPasswordField ? String(usualPasswordField.value) : "";

    return {
      username,
      password,
      "given-name": firstName,
      "family-name": lastName,
      "usage-name": String(usageName?.value || "").trim(),
      "full-name": fullName,
      email,
      tel,
      organization,
      "street-address": street,
      "address-line2": addressLine2,
      "postal-code": postalCode,
      city,
      state,
      country,
      bday,
      "bday-day": parsedBday.day,
      "bday-month": parsedBday.month,
      "bday-year": parsedBday.year,
    };
  }

  function parseExpiry(raw) {
    const cleaned = String(raw || "").trim();
    if (!cleaned) return { month: "", year4: "", year2: "" };

    // Format YYYYMM (1Password monthYear integer)
    const yyyymm = cleaned.match(/^(\d{4})(\d{2})$/);
    if (yyyymm) {
      return { month: yyyymm[2], year4: yyyymm[1], year2: yyyymm[1].slice(-2) };
    }
    // Format YYYY-MM or YYYY/MM
    const yyyyFirst = cleaned.match(/^(\d{4})\s*[-/]\s*(\d{1,2})$/);
    if (yyyyFirst) {
      const m = yyyyFirst[2].padStart(2, "0");
      return { month: m, year4: yyyyFirst[1], year2: yyyyFirst[1].slice(-2) };
    }
    // Format MM/YY, MM / YY, MM/YYYY, MM-YYYY
    const mmFirst = cleaned.match(/^(\d{1,2})\s*[-/]\s*(\d{2,4})$/);
    if (mmFirst) {
      const m = mmFirst[1].padStart(2, "0");
      const y4 = mmFirst[2].length === 2 ? `20${mmFirst[2]}` : mmFirst[2];
      return { month: m, year4: y4, year2: y4.slice(-2) };
    }
    return { month: "", year4: "", year2: "" };
  }

  function cardNetwork(raw) {
    const key = norm(raw || "").replace(/[\s_-]/g, "");
    return new Map([["mc", "Mastercard"], ["mastercard", "Mastercard"], ["visa", "Visa"],
      ["amex", "Amex"], ["americanexpress", "Amex"], ["maestro", "Maestro"], ["discover", "Discover"],
      ["jcb", "JCB"], ["unionpay", "UnionPay"], ["dinersclub", "Diners Club"]]).get(key) || "";
  }

  function detectCardBrand(digits) {
    if (digits.startsWith("4")) return "Visa";
    if (/^3[47]/.test(digits)) return "Amex";
    if (/^(5[1-5]|222[1-9]|22[3-9]\d|2[3-6]\d{2}|27[01]\d|2720)/.test(digits)) return "Mastercard";
    if (/^(6011|65)/.test(digits)) return "Discover";
    return "Carte";
  }

  function parseCardRecord(item) {
    const fields = Array.isArray(item?.custom_fields) ? item.custom_fields : [];
    const holder = findCustomField(
      fields,
      ["nom du titulaire", "titulaire", "cardholder", "name on card", "holder"],
      [],
    );
    const rawNumber = findCustomField(
      fields,
      ["numero", "number", "ccnum", "card number"],
      ["verification", "cvv", "cvc", "telephone", "phone", "pin"],
    );
    const digits = rawNumber.replace(/\D/g, "");
    const formattedNumber = digits.replace(/(.{4})/g, "$1 ").trim();
    const cvv = findCustomField(
      fields,
      ["verification", "cvv", "cvc", "csc", "cryptogramme", "code de securite"],
      [],
    );
    const rawExp = findCustomField(
      fields,
      ["date d'expiration", "expiration", "expiry", "expire", "exp"],
      ["valide a partir", "valid from"],
    );
    const exp = parseExpiry(rawExp);
    const brand =
      findCustomField(fields, ["type", "brand", "reseau", "network"], []) || detectCardBrand(digits);

    return {
      holder,
      digits,
      formattedNumber,
      last4: digits.slice(-4),
      brand,
      cvv,
      expMonth: exp.month,
      expYear4: exp.year4,
      expYear2: exp.year2,
    };
  }

  function formatCardValueForField(field, card, kind) {
    if (!card) return "";
    switch (kind) {
      case "cc-name":
        return card.holder || "";
      case "cc-number":
        if (!card.digits) return "";
        if (field && field.maxLength && field.maxLength <= card.digits.length) {
          return card.digits;
        }
        return card.formattedNumber || card.digits;
      case "cc-type":
        return cardNetwork(card.brand);
      case "cc-csc":
        return card.cvv || "";
      case "cc-exp-month":
        return card.expMonth || "";
      case "cc-exp-year": {
        const hint = norm([field?.placeholder, field?.ariaLabel, field?.label].join(" "));
        const short = field?.maxLength === 2 || /\b(?:yy|aa|jj)\b/.test(hint);
        return short ? card.expYear2 || "" : card.expYear4 || card.expYear2 || "";
      }
      case "cc-exp": {
        if (!card.expMonth || !card.expYear2) return "";
        if (field?.type === "month") return card.expYear4 + "-" + card.expMonth;
        const hint = norm([field?.placeholder, field?.ariaLabel, field?.label].join(" "));
        const mask = hint.match(/\bmm(\s*[/.-]?\s*)(y{4}|a{4}|j{4}|yy|aa|jj)\b/);
        const limit = field?.maxLength;
        // A seven-character mask can also mean "MM / YY". Respect explicit masks first.
        const long = mask ? mask[2].length === 4 : [6, 7, 9].includes(limit);
        const year = long && (!limit || limit >= 6) ? card.expYear4 : card.expYear2;
        let separator = mask ? mask[1] : "/";
        if (limit && 2 + year.length + separator.length > limit) {
          separator = limit > 2 + year.length ? separator.trim() : "";
        }
        return card.expMonth + separator + year;
      }
      default:
        return "";
    }
  }

  function matchSelectOption(options, rawValue, fieldKind) {
    if (!Array.isArray(options) || !rawValue) return null;
    const target = norm(rawValue);
    if (!target) return null;

    if (fieldKind === "cc-type") {
      const network = cardNetwork(rawValue);
      if (!network) return null;
      return options.find(opt => cardNetwork(opt.value) === network || cardNetwork(opt.text) === network)?.value ?? null;
    }
    // 1. Exact value or text match
    for (const opt of options) {
      if (norm(opt.value) === target || norm(opt.text) === target) return opt.value;
    }

    // 2. Day select matching ("07" <-> "7")
    if (fieldKind === "bday-day") {
      const targetDay = parseInt(target, 10);
      if (targetDay >= 1 && targetDay <= 31) {
        const plain = String(targetDay);
        const padded = plain.padStart(2, "0");
        for (const opt of options) {
          const v = norm(opt.value);
          const t = norm(opt.text);
          if (v === plain || v === padded || t === plain || t === padded) return opt.value;
        }
      }
    }

    // 3. Month select matching ("08" -> "8", "08 - Août", "August", etc.)
    if (fieldKind === "cc-exp-month" || fieldKind === "bday-month") {
      const monthIdx = parseInt(target, 10) - 1;
      if (monthIdx >= 0 && monthIdx < 12) {
        const aliases = MONTH_NAMES[monthIdx];
        for (const opt of options) {
          const v = norm(opt.value);
          const t = norm(opt.text);
          if (aliases.includes(v) || aliases.includes(t)) return opt.value;
          const leadingNum = t.match(/^0?(\d{1,2})\b/);
          if (leadingNum && parseInt(leadingNum[1], 10) === monthIdx + 1) return opt.value;
          if (aliases.some((alias) => alias.length >= 3 && t.includes(alias))) return opt.value;
        }
      }
    }

    // 4. Year select matching ("2029" <-> "29", "1992")
    if (fieldKind === "cc-exp-year" || fieldKind === "bday-year") {
      const y4 = target.length === 2 ? `20${target}` : target;
      const y2 = y4.slice(-2);
      for (const opt of options) {
        const v = norm(opt.value);
        const t = norm(opt.text);
        if (v === y4 || t === y4 || (fieldKind === "cc-exp-year" && (v === y2 || t === y2))) {
          return opt.value;
        }
      }
    }

    // 4. Country select matching ("France" <-> "FR" / "FRA")
    if (fieldKind === "country") {
      let aliases = [target];
      for (const list of Object.values(COUNTRY_ALIASES)) {
        if (list.includes(target)) {
          aliases = list;
          break;
        }
      }
      for (const opt of options) {
        const v = norm(opt.value);
        const t = norm(opt.text);
        if (aliases.includes(v) || aliases.includes(t)) return opt.value;
      }
    }

    // 5. Fallback substring match on label
    for (const opt of options) {
      if (opt.value && norm(opt.text).includes(target)) return opt.value;
    }
    return null;
  }

  function randomInt(max, getRandomValuesFn) {
    const rng =
      getRandomValuesFn ||
      (typeof crypto !== "undefined" && crypto.getRandomValues
        ? (buf) => crypto.getRandomValues(buf)
        : null);
    if (!rng) throw new Error("CSPRNG indisponible");
    const limit = Math.floor(256 / max) * max;
    const buf = new Uint8Array(1);
    while (true) {
      rng(buf);
      if (buf[0] < limit) return buf[0] % max;
    }
  }

  function generateSmartPassword(options = {}, getRandomValuesFn) {
    const mode = options.mode || "random";
    if (mode === "pin") {
      const length = Math.max(4, Math.min(12, Number(options.length) || 6));
      let out = "";
      for (let i = 0; i < length; i += 1) {
        out += String(randomInt(10, getRandomValuesFn));
      }
      return out;
    }

    if (mode === "memorable") {
      const wordsCount = Math.max(3, Math.min(8, Number(options.words) || 4));
      const separator = options.separator || "-";
      const capitalize = options.capitalize !== false;
      const includeNumber = options.digits !== false;
      const picked = [];
      for (let i = 0; i < wordsCount; i += 1) {
        let word = MEMORABLE_WORDS[randomInt(MEMORABLE_WORDS.length, getRandomValuesFn)];
        if (capitalize) word = word[0].toUpperCase() + word.slice(1);
        picked.push(word);
      }
      if (includeNumber) {
        const idx = randomInt(picked.length, getRandomValuesFn);
        picked[idx] += String(randomInt(90, getRandomValuesFn) + 10);
      }
      return picked.join(separator);
    }

    // Default: strong random password
    const length = Math.max(8, Math.min(64, Number(options.length) || 20));
    const lower = "abcdefghijkmnopqrstuvwxyz";
    const upper = "ABCDEFGHJKLMNPQRSTUVWXYZ";
    const digits = "23456789";
    const defaultSymbols = "!@#$%&*+-=?_";
    const symbols = options.allowedSymbols
      ? [...defaultSymbols].filter(char => options.allowedSymbols.includes(char)).join("") || defaultSymbols
      : defaultSymbols;
    const useDigits = options.digits !== false;
    const useSymbols = options.symbols !== false;

    let alphabet = lower + upper;
    const required = [lower, upper];
    if (useDigits) {
      alphabet += digits;
      required.push(digits);
    }
    if (useSymbols) {
      alphabet += symbols;
      required.push(symbols);
    }

    const chars = required.map((set) => set[randomInt(set.length, getRandomValuesFn)]);
    while (chars.length < length) {
      chars.push(alphabet[randomInt(alphabet.length, getRandomValuesFn)]);
    }
    for (let i = chars.length - 1; i > 0; i -= 1) {
      const j = randomInt(i + 1, getRandomValuesFn);
      [chars[i], chars[j]] = [chars[j], chars[i]];
    }
    return chars.join("");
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
    const exceptions = exceptionRules(rulesText).filter((rule) =>
      labelsMatch(hostLabels, rule.split(".")),
    );
    if (exceptions.length) {
      const exception = exceptions.sort((left, right) => right.length - left.length)[0];
      const suffix = exception.split(".").slice(1).join(".");
      return leftOf(hostLabels, suffix);
    }
    let best = "*";
    for (const rule of parseRules(rulesText)) {
      const ruleLabels = rule.split(".");
      if (labelsMatch(hostLabels, ruleLabels) && ruleLabels.length >= best.split(".").length) {
        best = rule;
      }
    }
    const matched =
      best === "*"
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
    return /sign[\s-]?up|signup|register|create an account|créer un compte|creer un compte|inscription|s'inscrire/.test(
      String(text || "").toLowerCase(),
    );
  }

  function isSignupContext({
    text = "",
    hasLoginSubmit = false,
    passwordCount = 0,
    hasNewPassword = false,
  } = {}) {
    if (hasNewPassword) return true;
    if (passwordCount >= 2) return true;
    if (hasLoginSubmit) return false;
    return isSignup(text);
  }

  function hasCaptcha(text, { turnstileCompleted = false } = {}) {
    const markup = String(text || "");
    return /captcha/i.test(markup) || (!turnstileCompleted && /cf-turnstile/i.test(markup));
  }

  // A generic reCAPTCHA footer or a QR setup image is not a transcription prompt.
  function hasCaptchaPrompt(text) {
    if (/\bcaptcha\b/i.test(text)) return true;
    if (!/\b(?:image|picture)\b/i.test(text)) return false;
    const prompt = norm(text).replace(/\s+/g, " ").replace(/\bqr[ -]?code\b/g, "qr");
    return /\b(?:caracteres?|lettres?|chiffres?|code|characters?|letters?|digits?) (?:que vous voyez |you see |shown |displayed |visibles? |affiches? )?(?:dans|sur|de|in|on|from) (?:l['’ ]|the )?(?:image|picture)\b/.test(prompt);
  }

  function isCaptchaField(field, blob = buildBlob(field)) {
    return field.captchaContext === true || hasCaptcha(blob) || hasCaptchaPrompt(blob);
  }

  function hasTotpModalContext(text) {
    const cleaned = norm(text);
    if (!cleaned) return false;
    return /(^|\b)(code a 6 chiffres|6.?digit code|six.?digit code|application d.?authentification|authenticator app|google authenticator|code de verification|verification code|code d.?authentification|authentication code|double authentification|authentification a deux facteurs|two.?factor|2.?factor|2fa|one.?time code|one.?time password|code a usage unique|code de confirmation|confirmation code|entrez le code|enter the code|saisissez le code|code genere|generated code)(\b|$)/.test(
      cleaned,
    );
  }

  /**
   * Text around a code field saying the code was sent by SMS, call or e-mail, with no mention
   * of an authenticator app (which the vault can stand in for).
   */
  function hasDeliveredCodeContext(text) {
    const cleaned = norm(text).replace(/[\u2010-\u2015]/g, "-").replace(/\s+/g, " ");
    if (!cleaned) return false;
    if (
      /(authenticator|application d.?authentification|appli d.?authentification|authentication app|authenticator app|code de l.?application|code from (your|the) app|totp)/.test(
        cleaned,
      )
    ) {
      return false;
    }
    // A recovery screen can ask the user to check their inbox without
    // saying that a code has been sent. A bare e-mail label isn't enough.
    if (/\b(?:consultez|verifiez|regardez|ouvrez) (?:vos|votre|les?) (?:e-?mails?|courriels?|boite (?:de reception|mail))\b/.test(cleaned) ||
        /\b(?:check|open|look in) (?:your |the )?(?:e-?mails?|inbox)\b/.test(cleaned) ||
        /\b(?:saisissez|entrez|tapez) (?:un|le|votre) code de (?:recuperation|secours)\b/.test(cleaned) ||
        /\b(?:enter|type) (?:a |the |your )?(?:recovery|backup) code\b/.test(cleaned)) return true;
    // "Entrez le code reçu sur votre adresse email", "the code you received on your phone".
    if (/\bcode (?:\S+ ){0,4}(?:recu|received) (?:par|sur|a|dans|by|via|on|in|at) (?:\S+ ){0,3}(?:e-?mail|courriel|mail|boite|inbox|telephone|mobile|phone)\b/.test(cleaned)) return true;
    return /(^|\b)(sms|texto|text message|appel vocal|voice call|m.?appeler|call me|par e-?mail|by e-?mail|via e-?mail|nous venons de vous envoyer|nous vous avons envoye|we (just )?sent|we.?ve sent|has been sent|a ete envoye)(\b|$)/.test(
      cleaned,
    );
  }

  /**
   * "Se connecter avec Google", "Continue with OpenRouter"… open another service: such a button
   * never submits the page's own login form.
   */
  function isThirdPartySignInLabel(text) {
    const cleaned = norm(text).replace(/\s+/g, " ").trim();
    return /(^|\s)(avec|with|via|using)\s+\S/.test(cleaned);
  }

  function isSubmitLabel(text) {
    const value = String(text || "").trim().toLowerCase();
    return SUBMIT_LABELS.some((label) => value === label || value.startsWith(`${label} `));
  }

  function isTotpConfirmLabel(text) {
    const cleaned = norm(text).replace(/[^a-z0-9\s]/g, " ").replace(/\s+/g, " ").trim();
    if (!cleaned || cleaned.length > 42) return false;
    if (
      /(^|\b)(annuler|cancel|fermer|close|retour|back|precedent|previous|ignorer|skip|renvoyer|resend|reessayer|try again|autre|other|aide|help|secours|recovery|backup)(\b|$)/.test(
        cleaned,
      )
    ) {
      return false;
    }
    if (isSubmitLabel(cleaned)) return true;
    const confirmLabels = [
      "suivant",
      "next",
      "continuer",
      "continue",
      "poursuivre",
      "valider",
      "confirmer",
      "confirm",
      "verifier",
      "verify",
      "activer",
      "enable",
      "activate",
      "terminer",
      "done",
      "finish",
      "envoyer",
      "submit",
      "enregistrer",
      "save",
      "ok",
    ];
    return confirmLabels.some((label) => cleaned === label || cleaned.startsWith(`${label} `));
  }

  function shouldAutoSubmit(context) {
    if (!context || context.enabled === false) return false;
    if (context.signup || context.captcha || context.emptyRequired) return false;
    return true;
  }

  const TRUSTED_AUTH_GROUPS = [
    new Set(["apple.com", "icloud.com", "me.com", "mac.com"]),
    new Set([
      "microsoft.com",
      "microsoftonline.com",
      "live.com",
      "outlook.com",
      "office.com",
      "office365.com",
      "xbox.com",
    ]),
    new Set(["google.com", "youtube.com", "gmail.com"]),
  ];

  function areSameSiteOrTrustedAuth(hostA, hostB, rulesText) {
    if (!rulesText || !String(rulesText).trim()) return false;
    const siteA = registrableDomain(hostA, rulesText);
    const siteB = registrableDomain(hostB, rulesText);
    if (!siteA || !siteB || !siteA.includes(".") || !siteB.includes(".")) return false;
    if (siteA === siteB) return true;
    return TRUSTED_AUTH_GROUPS.some((group) => group.has(siteA) && group.has(siteB));
  }

  function inCrossOriginFrame(accessThrew, pageOrigin, parentOrigin) {
    if (accessThrew) return true;
    if (!parentOrigin) return false;
    return pageOrigin !== parentOrigin;
  }

  function isForeignLoginFrame(accessThrew, pageOrigin, parentOrigin, ancestorOrigins, rulesText) {
    if (!inCrossOriginFrame(accessThrew, pageOrigin, parentOrigin)) {
      return false;
    }
    const ancestors = Array.isArray(ancestorOrigins)
      ? ancestorOrigins.filter((o) => typeof o === "string" && o.length > 0)
      : [];
    if (!ancestors.length || !pageOrigin) return true;
    try {
      const frameUrl = new URL(pageOrigin);
      if (frameUrl.protocol !== "https:") return true;
      for (const anc of ancestors) {
        const ancUrl = new URL(anc);
        if (ancUrl.protocol !== "https:") return true;
        if (!areSameSiteOrTrustedAuth(frameUrl.hostname, ancUrl.hostname, rulesText)) {
          return true;
        }
      }
      return false;
    } catch {
      return true;
    }
  }

  function remember(itemId, now) {
    return { itemId, until: now + PENDING_MS };
  }

  function readRemembered(pending, now) {
    if (!pending || now > pending.until) return null;
    return pending.itemId;
  }

  function parseOtpAuthUri(raw) {
    const trimmed = String(raw || "").trim();
    if (!/^otpauth:\/\/totp\//i.test(trimmed)) return null;
    try {
      const parsed = new URL(trimmed);
      const secret = (parsed.searchParams.get("secret") || "")
        .replace(/[\s-]+/g, "")
        .toUpperCase();
      if (!secret || secret.length < 8 || !/^[A-Z2-7]+=*$/.test(secret)) return null;
      const rawLabel = decodeURIComponent(parsed.pathname.replace(/^\/+/, ""));
      let issuer = (parsed.searchParams.get("issuer") || "").trim();
      let account = rawLabel.trim();
      const colonIdx = rawLabel.indexOf(":");
      if (colonIdx !== -1) {
        if (!issuer) issuer = rawLabel.slice(0, colonIdx).trim();
        account = rawLabel.slice(colonIdx + 1).trim();
      }
      const digits = parseInt(parsed.searchParams.get("digits") || "6", 10) || 6;
      const period = parseInt(parsed.searchParams.get("period") || "30", 10) || 30;
      return {
        uri: trimmed,
        issuer,
        account,
        secret,
        digits,
        period,
      };
    } catch {
      return null;
    }
  }

  function normalizeTotpInput(raw, { issuer = "", account = "" } = {}) {
    const trimmed = String(raw || "").trim();
    if (!trimmed) return null;
    if (/^otpauth:\/\//i.test(trimmed)) {
      const parsed = parseOtpAuthUri(trimmed);
      return parsed ? parsed.uri : null;
    }
    const cleanSecret = trimmed.replace(/[\s-]+/g, "").toUpperCase();
    if (cleanSecret.length < 16 || !/^[A-Z2-7]+=*$/.test(cleanSecret)) return null;
    const safeIssuer = String(issuer || "LocalVault").trim() || "LocalVault";
    const safeAccount = String(account || "Compte").trim() || "Compte";
    const label = `${encodeURIComponent(safeIssuer)}:${encodeURIComponent(safeAccount)}`;
    return `otpauth://totp/${label}?secret=${cleanSecret}&issuer=${encodeURIComponent(safeIssuer)}`;
  }

  function isQrCandidateRect(width, height) {
    if (!width || !height) return false;
    if (width < 80 || height < 80 || width > 560 || height > 560) return false;
    const ratio = width / height;
    return ratio >= 0.78 && ratio <= 1.28;
  }

  function scoreAccountForOtp(account, otp) {
    let score = 0;
    const targetAccount = norm(otp?.account || "");
    const targetIssuer = norm(otp?.issuer || "");
    const user = norm(account?.username || "");
    const title = norm(account?.title || "");
    if (targetAccount && user) {
      if (user === targetAccount) score += 100;
      else if (targetAccount.includes(user) || user.includes(targetAccount)) score += 45;
    }
    if (targetIssuer && title) {
      if (title === targetIssuer) score += 35;
      else if (title.includes(targetIssuer) || targetIssuer.includes(title)) score += 25;
    }
    if (account?._fromDomainMatch) score += 15;
    return score;
  }

  function partitionOtpAccounts(matches, otp) {
    if (!Array.isArray(matches) || !matches.length) {
      return {
        withoutTotp: [],
        withTotp: [],
        bestWithoutTotp: null,
        confidentWithoutTotp: null,
        exactWithTotp: null,
      };
    }
    const seen = new Set();
    const deduped = [];
    for (const entry of matches) {
      if (!entry || !entry.id || seen.has(entry.id)) continue;
      seen.add(entry.id);
      deduped.push(entry);
    }
    const sortByScore = (a, b) => scoreAccountForOtp(b, otp) - scoreAccountForOtp(a, otp);
    const withoutTotp = deduped.filter((m) => !m.has_totp).sort(sortByScore);
    const withTotp = deduped.filter((m) => Boolean(m.has_totp)).sort(sortByScore);
    const targetAccount = norm(otp?.account || "");
    const exactWithTotp = targetAccount
      ? withTotp.find((m) => norm(m.username || "") === targetAccount) || null
      : null;

    let confidentWithoutTotp = null;
    if (targetAccount) {
      const exactMatches = withoutTotp.filter((m) => norm(m.username || "") === targetAccount);
      if (exactMatches.length === 1) {
        confidentWithoutTotp = exactMatches[0];
      }
    }
    if (
      !confidentWithoutTotp &&
      deduped.length === 1 &&
      withoutTotp.length === 1 &&
      withoutTotp[0]._fromDomainMatch === true
    ) {
      const onlyUser = norm(withoutTotp[0].username || "");
      if (!targetAccount || !onlyUser || onlyUser === targetAccount) {
        confidentWithoutTotp = withoutTotp[0];
      }
    }

    return {
      withoutTotp,
      withTotp,
      bestWithoutTotp: withoutTotp[0] || null,
      confidentWithoutTotp,
      exactWithTotp,
    };
  }

  function isOtpSetupContext(pageText, hasQrCandidate = false) {
    const t = norm(pageText || "");
    if (!t) return false;
    const strongSetup =
      /(cle manuelle|impossible de scanner|manual entry|manual key|setup key|can.?t scan|unable to scan|scannez ce qr|scan this qr|scan the qr|code qr)/.test(
        t,
      );
    if (strongSetup) return true;
    if (!hasQrCandidate) return false;
    return /(authenticator|application d.?authentification|double authentification|authentification a deux facteurs|two.?factor|2fa|securisez votre compte|mot de passe a usage unique|code a 6 chiffres|6.?digit)/.test(
      t,
    );
  }

  function extractManualTotpFromCandidates(candidates, { pageText = "", issuer = "", account = "" } = {}) {
    if (!isOtpSetupContext(pageText, false)) return null;
    if (!Array.isArray(candidates)) return null;
    for (const raw of candidates) {
      const text = String(raw || "").trim();
      if (!text || text.length < 16 || text.length > 260) continue;
      if (/^otpauth:\/\//i.test(text)) {
        const parsed = parseOtpAuthUri(text);
        if (parsed) return parsed;
      }
      // Collapse whitespace/newlines/hyphens inside a manual Base32 block (e.g. wrapped across 2 lines)
      const compact = text.replace(/[\s-]+/g, "").toUpperCase();
      if (compact.length >= 16 && compact.length <= 128 && /^[A-Z2-7]+=*$/.test(compact)) {
        // Require a mix of letters and Base32 digits or >= 24 chars to avoid matching normal prose words
        const hasDigit = /[2-7]/.test(compact);
        const hasLetter = /[A-Z]/.test(compact);
        if (!hasLetter || (!hasDigit && compact.length < 24)) continue;
        const uri = normalizeTotpInput(compact, { issuer, account });
        const parsed = uri ? parseOtpAuthUri(uri) : null;
        if (parsed) return parsed;
      }
    }
    return null;
  }

  function matchAccountForOtp(matches, otp) {
    if (!Array.isArray(matches) || !matches.length) return null;
    const { withoutTotp, withTotp } = partitionOtpAccounts(matches, otp);
    if (withoutTotp.length) return withoutTotp[0];
    return withTotp[0] || matches[0];
  }

  function parseRecoveryCodes(raw) {
    if (Array.isArray(raw)) {
      const seen = new Set();
      const out = [];
      for (const entry of raw) {
        const code = typeof entry === "string" ? entry.trim() : String(entry?.code || "").trim();
        if (!code || seen.has(code)) continue;
        seen.add(code);
        out.push({ code, used: Boolean(typeof entry === "object" && entry?.used) });
      }
      return out;
    }
    const text = String(raw || "").trim();
    if (!text) return [];
    if (text.startsWith("[")) {
      try {
        const parsed = JSON.parse(text);
        if (Array.isArray(parsed)) return parseRecoveryCodes(parsed);
      } catch {
        /* Fallback to plain-text parsing */
      }
    }
    const tokens = [];
    for (const line of text.split(/[\r\n,;\t]+/)) {
      const cleaned = line.trim().replace(/^[\d.)\-•*\s]+(?=[A-Za-z0-9]{4,})/, "").trim();
      if (!cleaned) continue;
      if (/^[A-Za-z0-9]{3,6}(?:[\s-][A-Za-z0-9]{3,6}){1,3}$/.test(cleaned)) {
        tokens.push(cleaned);
      } else {
        for (const part of cleaned.split(/\s+/)) {
          if (part.length >= 4 && part.length <= 64) tokens.push(part);
        }
      }
    }
    const seen = new Set();
    const out = [];
    for (const code of tokens) {
      if (seen.has(code)) continue;
      seen.add(code);
      out.push({ code, used: false });
    }
    return out;
  }

  function serializeRecoveryCodes(entries) {
    return JSON.stringify(parseRecoveryCodes(entries));
  }

  function isRecoveryCodesPage(url) {
    if (!url) return false;
    const page = new URL(url);
    const route = /(?:^|\/)(?:recovery|backup)-codes(?:\/|\?|$)/i;
    return route.test(page.pathname) || route.test(page.hash.slice(1));
  }

  function hasRecoveryContext(pageText) {
    const t = norm(pageText || "").replace(/\s+/g, " ");
    // A one-time code by itself can be a sign-in challenge. Require the
    // separate instruction to save the batch of two-factor codes as well.
    return (
      (t.includes("codes a usage unique") &&
        /enregistrez (?:vos|les) codes d['’]authentification a (?:2|deux) facteurs/.test(t)) ||
      (t.includes("one-time codes") && /save your (?:two-factor authentication|2fa) codes/.test(t)) ||
      t.includes("codes de secours") ||
      t.includes("code de secours") ||
      t.includes("codes de recuperation") ||
      t.includes("code de recuperation") ||
      t.includes("recovery codes") ||
      t.includes("backup codes") ||
      t.includes("emergency codes") ||
      t.includes("scratch codes")
    );
  }

  function recoveryCodeShape(token) {
    const trimmed = String(token || "").trim();
    if (trimmed.length < 6 || trimmed.length > 28) return null;
    if (/^\d{4}[-/]\d{2}[-/]\d{2}$/.test(trimmed) || /^\d{2}[-/]\d{2}[-/]\d{4}$/.test(trimmed)) {
      return null;
    }
    const grouped = trimmed.match(/^([A-Za-z0-9]{3,8})(?:([- ])([A-Za-z0-9]{3,8})){1,3}$/);
    if (grouped) {
      const hasDash = trimmed.includes("-");
      const hasSpace = trimmed.includes(" ");
      if (hasDash && hasSpace) return null;
      const sep = hasDash ? "-" : " ";
      const parts = trimmed.split(sep);
      const hasDigit = /\d/.test(trimmed);
      const hasUpper = /[A-Z]/.test(trimmed);
      const hasLower = /[a-z]/.test(trimmed);
      const equalLengths = parts.every((p) => p.length === parts[0].length);

      // Reject Title-Case words like "Lire-moi" or "Local-Vault".
      if (hasUpper && hasLower && parts.some((p) => /^[A-Z][a-z]+$/.test(p))) {
        return null;
      }

      if (!hasDigit) {
        // Purely alphabetic recovery codes only occur as uniform ALL-CAPS equal-length groups (e.g. ABCD-EFGH).
        const allUpperAlpha = parts.every((p) => /^[A-Z]{4,8}$/.test(p));
        if (!allUpperAlpha || !equalLengths) return null;
      } else if (!equalLengths) {
        // Asymmetric groups (e.g. 5-3) are only plausible if the length delta is at most 1 and digits are spread out.
        const lengths = parts.map((p) => p.length);
        if (Math.max(...lengths) - Math.min(...lengths) > 1) return null;
        if ((trimmed.match(/\d/g) || []).length < 2) return null;
      }

      return `${sep}:${parts.map((p) => p.length).join("-")}`;
    }
    if (/^[A-Za-z0-9]{8,20}$/.test(trimmed) && /\d/.test(trimmed)) {
      // Reject ordinary version strings or single words ending in a lone digit (e.g. "release1").
      if (/^[A-Za-z]{5,}\d$/.test(trimmed)) return null;
      return `solid:${trimmed.length}`;
    }
    return null;
  }

  function recoveryCodeCaseClass(code) {
    const hasUpper = /[A-Z]/.test(code);
    const hasLower = /[a-z]/.test(code);
    if (hasUpper && hasLower) return "mixed";
    if (hasUpper) return "upper";
    if (hasLower) return "lower";
    return "digits";
  }

  function isValidRecoveryBatch(list) {
    if (list.length < 4 || list.length > 24) return false;

    // A batch cannot mix all-lowercase codes with all-uppercase or mixed-case codes.
    const nonDigitClasses = new Set(
      list.map(recoveryCodeCaseClass).filter((cls) => cls !== "digits"),
    );
    if (nonDigitClasses.size > 1) return false;

    const digitsCount = list.filter((code) => /\d/.test(code)).length;
    const allUpperGrouped = list.every((code) => /^[A-Z]{4,8}(?:[- ][A-Z]{4,8}){1,3}$/.test(code));
    if (!allUpperGrouped && digitsCount / list.length < 0.75) {
      return false;
    }

    // Real random recovery codes do not share the same 4-character prefix across more than half the batch.
    const prefixCounts = new Map();
    for (const code of list) {
      const prefix = code.replace(/[- ]/g, "").slice(0, 4).toLowerCase();
      if (prefix.length >= 4) {
        prefixCounts.set(prefix, (prefixCounts.get(prefix) || 0) + 1);
      }
    }
    for (const count of prefixCounts.values()) {
      if (count / list.length > 0.5) return false;
    }

    return true;
  }

  function extractRecoveryCodesFromCandidates(pageText, candidates, { requireContext = true } = {}) {
    if (requireContext && !hasRecoveryContext(pageText)) return [];
    const byShape = new Map();
    const seenGlobal = new Set();

    for (const raw of candidates || []) {
      const text = String(raw || "").trim();
      if (!text || text.length > 1200) continue;
      const lines = text.split(/[\r\n]+/).map((l) => l.trim()).filter((l) => l && l.length <= 60);
      for (const item of lines) {
        const shape = recoveryCodeShape(item);
        if (!shape || seenGlobal.has(item)) continue;
        seenGlobal.add(item);
        const cls = recoveryCodeCaseClass(item);
        const keys = cls === "digits" ? [`${shape}:digits`, `${shape}:lower`, `${shape}:upper`, `${shape}:mixed`] : [`${shape}:${cls}`];
        for (const key of keys) {
          if (!byShape.has(key)) byShape.set(key, []);
          byShape.get(key).push(item);
        }
      }
    }

    let best = [];
    for (const list of byShape.values()) {
      if (!isValidRecoveryBatch(list)) continue;
      if (list.length > best.length) best = list;
    }
    if (best.length < 4 || best.length > 24) return [];
    return best.map((code) => ({ code, used: false }));
  }

  function evaluatePasswordStrength(password) {
    const value = String(password || "");
    if (!value) return { label: "", tone: "" };
    let score = 0;
    if (value.length >= 8) score += 1;
    if (value.length >= 12) score += 1;
    if (value.length >= 16) score += 1;
    if (/[a-z]/.test(value) && /[A-Z]/.test(value)) score += 1;
    if (/\d/.test(value)) score += 1;
    if (/[^a-zA-Z0-9]/.test(value)) score += 1;
    if (score >= 5) return { label: "Fort", tone: "strong" };
    if (score >= 4) return { label: "Bon", tone: "good" };
    if (score >= 3) return { label: "Moyen", tone: "medium" };
    return { label: "Faible", tone: "weak" };
  }

  function formatTotpDisplay(code) {
    const clean = String(code || "").replace(/\s+/g, "");
    if (clean.length === 6) return `${clean.slice(0, 3)} • ${clean.slice(3)}`;
    if (clean.length === 8) return `${clean.slice(0, 4)} • ${clean.slice(4)}`;
    return clean;
  }

  function normalizedAlphaTitle(raw) {
    const cleaned = String(raw || "")
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      .toLowerCase()
      .trim()
      .replace(/^https?:\/\//i, "")
      .replace(/^www\./i, "")
      .replace(/\/+$/, "");
    const rootDomainMatch = cleaned.match(/^([a-z0-9-]+)\.[a-z]{2,}$/);
    return rootDomainMatch ? rootDomainMatch[1] : cleaned;
  }

  function compareItemsAlphabetically(a, b) {
    const titleCmp = normalizedAlphaTitle(a?.title).localeCompare(
      normalizedAlphaTitle(b?.title),
      "fr",
      { sensitivity: "base", numeric: true },
    );
    if (titleCmp !== 0) return titleCmp;
    const userA = String(a?.username || a?.subtitle || "").trim();
    const userB = String(b?.username || b?.subtitle || "").trim();
    const userCmp = userA.localeCompare(userB, "fr", { sensitivity: "base", numeric: true });
    if (userCmp !== 0) return userCmp;
    const rawA = String(a?.title || "").trim();
    const rawB = String(b?.title || "").trim();
    return rawA.localeCompare(rawB, "fr", { sensitivity: "base", numeric: true });
  }

  function compareSiteLoginsAlphabetically(a, b) {
    const userA = String(a?.username || "").trim();
    const userB = String(b?.username || "").trim();
    const primaryA = userA || normalizedAlphaTitle(a?.title);
    const primaryB = userB || normalizedAlphaTitle(b?.title);
    const primaryCmp = primaryA.localeCompare(primaryB, "fr", {
      sensitivity: "base",
      numeric: true,
    });
    if (primaryCmp !== 0) return primaryCmp;
    return compareItemsAlphabetically(a, b);
  }

  function compareFavoritesFirstAlphabetically(a, b) {
    const favDiff = (b?.favorite ? 1 : 0) - (a?.favorite ? 1 : 0);
    if (favDiff !== 0) return favDiff;
    return compareItemsAlphabetically(a, b);
  }

  // The desktop matches by hostname. Local development servers on the same
  // machine must also agree on the scheme and effective port.
  function localProject(url) {
    if (!url) return "";
    try {
      const raw = String(url).trim();
      const page = new URL(raw.includes("://") ? raw : "http://" + raw);
      return /^https?:$/.test(page.protocol) && /(?:^|\.)localhost\.?$/.test(page.hostname)
        ? page.origin : "";
    } catch {
      return "";
    }
  }

  function matchesProject(item, project) {
    return !project || (Array.isArray(item?.urls) && item.urls.some(url => localProject(url) === project));
  }

  // Older desktop hosts match by domain across all item types. Keep technical
  // records in the vault and the explicit search, never in login suggestions.
  function isLoginSuggestion(item) {
    if (item?.kind !== "login") return false;
    // Imported service credentials can carry a real email as the username.
    const title = String(item.title || "").normalize("NFD").replace(/\p{M}/gu, "").replace(/[_-]+/g, " ");
    if (/\b(?:mcp|api\s*(?:key|token|secret)|cle\s*api|(?:access|refresh|bearer)\s*token|client\s*secret|(?:private|secret|ssh)\s*key|service account)\b/i.test(title)) return false;
    if (String(item.username || "").trim()) return true;
    // Some imports stored API credentials as logins without an account name.
    return !/\b(?:api|oauth2?|ssh|client[ _-]?secret|access[ _-]?token|private[ _-]?key)\b/i.test(item.title || "");
  }

  // Only rank logins already matched by the host. A path is never a grant to fill.
  function loginPageScores(matches, pageUrl, loginHint) {
    const scores = new Map();
    if (!pageUrl || matches.length < 2) return scores;
    let page;
    try {
      page = new URL(pageUrl);
    } catch {
      return scores;
    }
    if (!/^https?:$/.test(page.protocol)) return scores;
    const path = page.pathname.replace(/\/+$/, "");
    const adminArea = /(?:^|\/)(?:admin|administrator|wp-admin)(?=\/|$)/i.exec(path);
    if (!path) return scores;
    // A placeholder can influence ordering on an admin page, never select an account or start a fill.
    const hint = adminArea && String(loginHint || "").trim().toLowerCase();
    for (const item of matches) {
      const role = String(item?.username || "").trim().split("@")[0];
      const administrator = adminArea && (/^(?:admin|administrator|administrateur)(?:\+[^@]+)?$/i.test(role) ||
        /\b(?:admin|administrator|administrateur)\b/i.test(item?.title || ""));
      let score = 0;
      for (const value of Array.isArray(item?.urls) ? item.urls : []) {
        let saved;
        try {
          saved = new URL(value);
        } catch {
          continue;
        }
        if (saved.origin !== page.origin) continue;
        const savedPath = saved.pathname.replace(/\/+$/, "");
        if (!savedPath) continue;
        if (savedPath === path) {
          score = 3;
          break;
        }
        if (adminArea) {
          const area = path.slice(0, adminArea.index + adminArea[0].length);
          if (savedPath === area || savedPath.startsWith(area + "/")) score = 2;
        }
      }
      // Many vaults save the same sign-in URL for every role. A matching admin
      // address and role together outweigh even a recent client saved on this path.
      const roleScore = administrator ? 1 : 0;
      const matchesHint = hint && hint === String(item?.username || "").trim().toLowerCase();
      const hintScore = matchesHint ? (administrator ? 13 : 2) : 0;
      scores.set(item, score * 4 + roleScore + hintScore);
    }
    return scores;
  }

  function compareRecentThenFavAlpha(a, b, preferredLower, pageScores) {
    if (preferredLower) {
      const aExact = String(a?.username || "").trim().toLowerCase() === preferredLower ? 1 : 0;
      const bExact = String(b?.username || "").trim().toLowerCase() === preferredLower ? 1 : 0;
      if (aExact !== bExact) return bExact - aExact;
    }
    const pageDiff = (pageScores.get(b) || 0) - (pageScores.get(a) || 0);
    if (pageDiff !== 0) return pageDiff;
    const scoreDiff = (Number(b && b._recentScore) || 0) - (Number(a && a._recentScore) || 0);
    if (scoreDiff !== 0) return scoreDiff;
    const atDiff = (Number(b && b._recentAt) || 0) - (Number(a && a._recentAt) || 0);
    if (atDiff !== 0) return atDiff;
    const favDiff = (b?.favorite ? 1 : 0) - (a?.favorite ? 1 : 0);
    if (favDiff !== 0) return favDiff;
    return compareSiteLoginsAlphabetically(a, b);
  }

  const DISPLAY_IDENTITY_STOPWORDS = new Set([
    "connexion",
    "connecter",
    "inscription",
    "mot",
    "passe",
    "password",
    "login",
    "log",
    "sign",
    "signin",
    "compte",
    "comptes",
    "account",
    "continuer",
    "continue",
    "suivant",
    "next",
    "oublie",
    "forgot",
    "identifiant",
    "identifiants",
    "email",
    "mail",
    "adresse",
    "securite",
    "security",
    "valider",
    "entrer",
    "enter",
    "confirmer",
    "confirm",
    "verifier",
    "verify",
    "facebook",
    "google",
    "microsoft",
    "apple",
    "linkedin",
    "instagram",
    "github",
    "localvault",
    "avatar",
    "photo",
    "profil",
    "profile",
    "logo",
  ]);

  const USERNAME_TLD_STOPWORDS = new Set([
    "com",
    "net",
    "org",
    "gov",
    "edu",
    "app",
    "dev",
    "www",
    "http",
    "https",
  ]);

  function normalizeIdentityTokens(raw) {
    return String(raw || "")
      .toLowerCase()
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      .split(/[^a-z0-9]+/)
      .filter((t) => t.length >= 3 && !DISPLAY_IDENTITY_STOPWORDS.has(t));
  }

  /**
   * Matches visible identity labels (e.g. full name or email displayed in a password-only
   * re-auth modal) against candidate login entries' usernames without false positives from site titles.
   * @param {Array<{ username?: string, title?: string }>} matches
   * @param {string[]} candidateTexts
   */
  function matchDisplayedIdentityToEntry(matches, candidateTexts) {
    if (!Array.isArray(matches) || !matches.length || !Array.isArray(candidateTexts)) return null;
    const cleanedCandidates = candidateTexts
      .map((t) => String(t || "").trim())
      .filter((t) => t.length >= 3 && t.length <= 160);
    if (!cleanedCandidates.length) return null;

    // 1. Exact email match takes immediate precedence
    const emailRe = /[^\s@<>()[\],;:"']+@[^\s@<>()[\],;:"']+\.[a-z]{2,}/i;
    for (const text of cleanedCandidates) {
      const m = text.match(emailRe);
      if (!m) continue;
      const needle = m[0].toLowerCase();
      const exact = matches.find(
        (entry) => String(entry?.username || "").trim().toLowerCase() === needle,
      );
      if (exact) return exact;
    }

    // 2. Score each candidate text in priority order against entry usernames only
    for (const text of cleanedCandidates) {
      const tokens = [...new Set(normalizeIdentityTokens(text))];
      if (!tokens.length || tokens.length > 6) continue;

      let best = null;
      let bestScore = 0;
      let tied = false;

      for (const entry of matches) {
        const rawUser = String(entry?.username || "")
          .trim()
          .toLowerCase()
          .normalize("NFD")
          .replace(/[\u0300-\u036f]/g, "");
        if (!rawUser) continue;
        const userTokens = rawUser
          .split(/[^a-z0-9]+/)
          .filter((t) => t.length >= 2 && !USERNAME_TLD_STOPWORDS.has(t));

        let score = 0;
        let matchedCount = 0;
        for (const tok of tokens) {
          if (userTokens.includes(tok)) {
            score += 3;
            matchedCount += 1;
          } else if (tok.length >= 4 && rawUser.includes(tok)) {
            score += 1.5;
            matchedCount += 1;
          }
        }
        if (tokens.length >= 2 && matchedCount === tokens.length) {
          score += 2;
        }
        if (score > bestScore) {
          best = entry;
          bestScore = score;
          tied = false;
        } else if (score > 0 && score === bestScore) {
          tied = true;
        }
      }

      if (best && bestScore >= 3 && !tied) {
        return best;
      }
    }
    return null;
  }

  function rankLoginMatchesForQuery(matches, query, preferredUsername = "", pageUrl = "", loginHint = "") {
    if (!Array.isArray(matches)) return [];
    const needle = String(query || "").trim().toLowerCase();
    const preferredLower = String(preferredUsername || "").trim().toLowerCase();
    const pageScores = loginPageScores(matches, pageUrl, loginHint);
    if (!needle) {
      return matches.slice().sort((a, b) => compareRecentThenFavAlpha(a, b, preferredLower, pageScores));
    }

    const scored = [];
    for (let index = 0; index < matches.length; index += 1) {
      const item = matches[index];
      if (!item) continue;
      const username = String(item.username || "").trim().toLowerCase();
      const title = String(item.title || "").trim().toLowerCase();
      let rank = -1;
      if (username === needle) rank = 0;
      else if (username.startsWith(needle)) rank = 1;
      else if (username.includes(needle)) rank = 2;
      else if (title.startsWith(needle)) rank = 3;
      else if (title.includes(needle)) rank = 4;
      if (rank >= 0) scored.push({ item, rank, index });
    }
    scored.sort(
      (a, b) => a.rank - b.rank || compareRecentThenFavAlpha(a.item, b.item, preferredLower, pageScores),
    );
    return scored.map((entry) => entry.item);
  }

  const BRAND_HOSTING_SUFFIXES = [
    "workers.dev",
    "pages.dev",
    "vercel.app",
    "netlify.app",
    "fly.dev",
    "github.io",
    "gitlab.io",
    "onrender.com",
    "railway.app",
    "herokuapp.com",
    "web.app",
    "firebaseapp.com",
    "azurewebsites.net",
    "appspot.com",
    "cloudfront.net",
    "trycloudflare.com",
    "ngrok-free.app",
    "ngrok.io",
    "replit.app",
    "lovable.app",
    "bolt.host",
    "deno.dev",
    "surge.sh",
    "pythonanywhere.com",
    "myshopify.com",
    "webflow.io",
    "framer.website",
    "notion.site",
    "carrd.co",
    "supabase.co",
  ];

  const BRAND_MULTI_PART_TLDS = new Set([
    "co.uk", "org.uk", "ac.uk", "gov.uk", "com.au", "net.au", "org.au", "co.jp", "ne.jp",
    "co.nz", "com.br", "com.mx", "co.za", "co.in", "com.sg", "com.hk", "com.tw", "com.tr",
    "com.ar", "com.co", "gouv.fr", "asso.fr", "com.fr", "co.il", "co.kr", "com.cn", "com.es",
    "com.pl", "com.ua",
  ]);

  const BRAND_NOISE_SUBDOMAINS = new Set([
    "www", "app", "apps", "login", "signin", "auth", "oauth", "account", "accounts", "my",
    "portal", "dashboard", "dash", "console", "admin", "id", "sso", "mail", "m", "mobile",
    "secure", "web", "client", "clients", "api", "staging", "stage", "dev", "beta", "preview",
    "prod",
  ]);

  const KNOWN_BRAND_BY_DOMAIN = {
    "github.com": "GitHub",
    "gitlab.com": "GitLab",
    "cloudflare.com": "Cloudflare",
    "ovh.com": "OVHcloud",
    "ovhcloud.com": "OVHcloud",
    "google.com": "Google",
    "google.fr": "Google",
    "gmail.com": "Google",
    "apple.com": "Apple",
    "icloud.com": "Apple",
    "microsoft.com": "Microsoft",
    "live.com": "Microsoft",
    "outlook.com": "Microsoft",
    "linkedin.com": "LinkedIn",
    "youtube.com": "YouTube",
    "youtu.be": "YouTube",
    "tiktok.com": "TikTok",
    "paypal.com": "PayPal",
    "openai.com": "OpenAI",
    "chatgpt.com": "OpenAI",
    "claude.ai": "Anthropic",
    "anthropic.com": "Anthropic",
    "whatsapp.com": "WhatsApp",
    "revenuecat.com": "RevenueCat",
    "1password.com": "1Password",
  };

  const BRAND_COMPOUND_PARTS = new Set([
    "air", "auto", "back", "bank", "base", "bill", "bit", "block", "blue", "book", "bot", "box",
    "brand", "bridge", "build", "card", "cart", "cast", "chat", "check", "clear", "click", "cloud",
    "code", "coin", "compress", "connect", "core", "craft", "credit", "cross", "cyber", "dark",
    "dash", "data", "deep", "dep", "desk", "dev", "doc", "drive", "drop", "easy", "edge", "email",
    "ever", "fast", "file", "fire", "first", "flow", "font", "forge", "form", "frame", "free",
    "front", "full", "gate", "genius", "git", "glint", "good", "green", "grid", "guard", "hash",
    "help", "high", "home", "host", "hotel", "hub", "hyper", "icon", "image", "inbox", "info",
    "insta", "keep", "key", "kiln", "kit", "lab", "labs", "land", "launch", "lead", "lens", "life",
    "light", "line", "link", "list", "live", "load", "lobby", "local", "lock", "log", "logic",
    "mail", "make", "map", "mark", "master", "media", "meet", "memory", "meta", "micro", "mind",
    "mobile", "money", "motion", "name", "net", "next", "node", "note", "nova", "one", "open",
    "pack", "page", "pages", "panel", "pass", "pay", "peak", "photo", "pilot", "pixel", "plan",
    "play", "plus", "pocket", "point", "port", "post", "power", "press", "prime", "print", "pro",
    "proof", "proton", "pulse", "push", "quick", "rail", "rapid", "read", "real", "red", "rocket",
    "safe", "sale", "sales", "scan", "screen", "script", "search", "secure", "seed", "send",
    "sense", "server", "share", "sheet", "shield", "shift", "ship", "shop", "short", "show",
    "side", "sign", "site", "sky", "slack", "slate", "smart", "snap", "social", "soft", "solar",
    "solid", "sonar", "sound", "source", "space", "spark", "speed", "split", "spot", "spring",
    "square", "stack", "stage", "star", "start", "stat", "stock", "store", "story", "stream",
    "studio", "style", "suite", "super", "sure", "swap", "swift", "sync", "table", "tag", "talk",
    "task", "team", "tech", "test", "text", "theme", "think", "time", "tool", "tools", "top",
    "touch", "track", "trade", "tree", "trust", "tube", "turbo", "type", "ultra", "unit", "user",
    "vault", "vector", "video", "view", "voice", "wallet", "watch", "wave", "way", "web", "white",
    "wiki", "wire", "wise", "word", "work", "works", "world", "wright", "write", "zero", "zone",
  ]);

  function titleCaseBrandWord(word) {
    if (!word) return "";
    if (word.length <= 2 && /^[a-z]+$/.test(word)) return word.toUpperCase();
    return word[0].toUpperCase() + word.slice(1).toLowerCase();
  }

  function formatBrandSlug(slug) {
    const clean = String(slug || "").trim().toLowerCase();
    if (!clean) return "";
    if (clean.includes("-") || clean.includes("_")) {
      return clean
        .split(/[-_]+/)
        .filter(Boolean)
        .map(titleCaseBrandWord)
        .join(" ");
    }
    if (/^[a-z]{6,24}$/.test(clean) && !BRAND_COMPOUND_PARTS.has(clean)) {
      for (let i = 3; i <= clean.length - 3; i += 1) {
        const left = clean.slice(0, i);
        const right = clean.slice(i);
        if (BRAND_COMPOUND_PARTS.has(left) && BRAND_COMPOUND_PARTS.has(right)) {
          return titleCaseBrandWord(left) + titleCaseBrandWord(right);
        }
      }
    }
    return clean[0].toUpperCase() + clean.slice(1);
  }

  const API_TOKEN_STRONG =
    /sk-or-v1-[A-Za-z0-9_-]{20,}|sk-ant-[A-Za-z0-9_-]{20,}|sk-(?:proj|live|test)-[A-Za-z0-9_-]{20,}|ghp_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|gho_[A-Za-z0-9]{20,}|glpat-[A-Za-z0-9_-]{16,}|xox[baprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|cfut_[A-Za-z0-9_-]{20,}|cfat_[A-Za-z0-9_-]{20,}/;
  const API_TOKEN_CONTEXT =
    /\b(api[\s_-]?key|api[\s_-]?token|access[\s_-]?token|secret[\s_-]?key|client[\s_-]?secret|bearer token|jeton|your new key)\b|(?:^|[^0-9A-Za-z_])cl[ée](?=[^0-9A-Za-z_]|$)/i;
  const API_TOKEN_GENERIC =
    /\b(?=[A-Za-z0-9_-]*[A-Za-z])(?=[A-Za-z0-9_-]*\d)[A-Za-z0-9_-]{32,128}\b/;
  const API_TOKEN_UUID =
    /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

  /**
   * A freshly shown API key or token. Known prefixes are enough.
   * A generic secret still needs a nearby label (clé, jeton, API token…).
   * @param {string} value
   * @param {string} context
   * @returns {string}
   */
  function findApiToken(value, context) {
    const raw = String(value || "").replace(/\s+/g, " ").trim();
    if (!raw || raw.length > 500) return "";
    const strong = raw.match(API_TOKEN_STRONG);
    if (strong && strong[0].length >= 20 && strong[0].length <= 256) return strong[0];
    const around = `${context || ""} ${raw.slice(0, 80)}`;
    if (!API_TOKEN_CONTEXT.test(around)) return "";
    const generic = raw.match(API_TOKEN_GENERIC);
    if (!generic || API_TOKEN_UUID.test(generic[0])) return "";
    if (/^eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+$/.test(generic[0])) {
      if (!/\b(api|cl[ée]|jeton|secret key|access token)\b/i.test(String(context || ""))) return "";
    }
    return generic[0];
  }

  function inferBrandTitleFromUrl(rawUrl) {
    const trimmed = String(rawUrl || "").trim();
    if (!trimmed) return "";
    let host = "";
    try {
      const normalized = /^https?:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`;
      host = new URL(normalized).hostname.toLowerCase().replace(/^www\./, "");
    } catch {
      return "";
    }
    if (!host) return "";
    if (host === "localhost" || host === "127.0.0.1") return "Localhost";
    if (/^\d{1,3}(\.\d{1,3}){3}$/.test(host)) return host;

    for (const [domain, brandName] of Object.entries(KNOWN_BRAND_BY_DOMAIN)) {
      if (host === domain || host.endsWith(`.${domain}`)) {
        return brandName;
      }
    }

    for (const suffix of BRAND_HOSTING_SUFFIXES) {
      if (host.endsWith(`.${suffix}`)) {
        const prefix = host.slice(0, -(suffix.length + 1));
        const labels = prefix.split(".").filter(Boolean);
        const meaningful = labels.filter((l) => !BRAND_NOISE_SUBDOMAINS.has(l));
        const picked = meaningful[0] || labels[0] || "";
        return formatBrandSlug(picked);
      }
    }

    const parts = host.split(".").filter(Boolean);
    if (parts.length < 2) return formatBrandSlug(parts[0] || "");
    const lastTwo = `${parts[parts.length - 2]}.${parts[parts.length - 1]}`;
    const tldLen = parts.length >= 3 && BRAND_MULTI_PART_TLDS.has(lastTwo) ? 2 : 1;
    return formatBrandSlug(parts[parts.length - tldLen - 1] || parts[0]);
  }

  return {
    PENDING_MS,
    normalizedAlphaTitle,
    inferBrandTitleFromUrl,
    findApiToken,
    compareItemsAlphabetically,
    compareFavoritesFirstAlphabetically,
    classifyField,
    classifyDetailedField,
    asksForEmail,
    isPaymentFieldKind,
    isIdentityFieldKind,
    isPublicHandle,
    detectFieldGroup,
    pickFields,
    pickStructuredFields,
    pickLoginPairForField,
    parseBirthDate,
    isUsualPasswordField,
    fieldPresets,
    parseIdentityRecord,
    parseCardRecord,
    formatCardValueForField,
    matchSelectOption,
    cardNetwork,
    generateSmartPassword,
    parseOtpAuthUri,
    normalizeTotpInput,
    isQrCandidateRect,
    isOtpSetupContext,
    extractManualTotpFromCandidates,
    matchAccountForOtp,
    partitionOtpAccounts,
    parseRecoveryCodes,
    serializeRecoveryCodes,
    isRecoveryCodesPage,
    hasRecoveryContext,
    extractRecoveryCodesFromCandidates,
    evaluatePasswordStrength,
    formatTotpDisplay,
    isApiCredentialField,
    localProject,
    matchesProject,
    isLoginSuggestion,
    rankLoginMatchesForQuery,
    matchDisplayedIdentityToEntry,
    registrableDomain,
    isSignup,
    isSignupContext,
    hasCaptcha,
    hasCaptchaPrompt,
    isCaptchaField,
    hasTotpModalContext,
    hasDeliveredCodeContext,
    isSubmitLabel,
    isThirdPartySignInLabel,
    isTotpConfirmLabel,
    shouldAutoSubmit,
    inCrossOriginFrame,
    isForeignLoginFrame,
    remember,
    readRemembered,
  };
});
