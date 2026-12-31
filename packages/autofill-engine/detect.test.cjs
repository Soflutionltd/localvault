const test = require("node:test");
const assert = require("node:assert/strict");
const detect = require("./detect.js");

const RULES = `
com
uk
co.uk
*.ck
github.io
!www.ck
`;

test("masked API keys never take part in credential pairing", () => {
  for (const hints of [{label:"Clé API"}, {ariaLabel:"API key"}, {name:"apiKey"}, {id:"access_token"},
    {name:"client-secret"}, {placeholder:"sk-ant-…"}, {placeholder:"sk-..."}, {placeholder:"sk-…"}]) {
    const key = {type:"password", autocomplete:"off", ...hints};
    assert.equal(detect.classifyDetailedField(key), "ignore");
    assert.equal(detect.classifyDetailedField({...key, type:"text"}), "ignore");
    const password = {type:"password", autocomplete:"current-password", name:"password"};
    assert.equal(detect.pickStructuredFields([key,password]).login.password, password);
    assert.equal(detect.pickFields([key]).password, null);
  }
  assert.equal(detect.classifyDetailedField({type:"password", label:"Account password", autocomplete:"off"}), "password");
  assert.equal(detect.classifyDetailedField({type:"text", name:"token", autocomplete:"one-time-code"}), "totp");
});

test("tells a sign-in-with-another-service button from a login submit", () => {
  for (const label of ["Se connecter avec OpenRouter", "Continue with Google", "Sign in with Apple", "Connexion via Microsoft"]) {
    assert.equal(detect.isThirdPartySignInLabel(label), true, label);
  }
  for (const label of ["Se connecter", "Connexion", "Suivant", "Continue", "Log in"]) {
    assert.equal(detect.isThirdPartySignInLabel(label), false, label);
  }
});

test("email login identifiers use the profile email while text usernames keep their alias", () => {
  for (const autocomplete of ["username", "username webauthn", "section-login username"]) {
    const field = { type: "email", id: "email", autocomplete };
    assert.equal(detect.classifyDetailedField(field), "email");
    assert.equal(detect.classifyField(field), "username");
    const { login, identity } = detect.pickStructuredFields([field]);
    assert.equal(login.username, field);
    assert.equal(identity.email, field);
    assert.equal(identity.username, undefined);
  }
  assert.equal(detect.classifyDetailedField({ type: "text", autocomplete: "username" }), "username");
});

test("text login fields distinguish email-only prompts from aliases and mixed identifiers", () => {
  const field = {type: "text", name: "username", autocomplete: "username webauthn"};
  for (const hint of [{label: "E-mail *"}, {ariaLabel: "Adresse e‑mail"}, {inputMode: "email"},
    {placeholder: "Business email"}, {id: "user_email"}, {name: "emailAddress"}]) {
    const {identity} = detect.pickStructuredFields([{...field, ...hint}]);
    assert.ok(identity.email, JSON.stringify(hint));
    assert.equal(identity.username, undefined);
  }
  for (const label of ["Pseudo", "Email or Phone Number", "Identifiant ou e-mail", "Username / email"]) {
    assert.equal(detect.classifyDetailedField({...field, label}), "username", label);
  }
});

test("email hints do not expose an address as a public handle or overwrite a verification code", () => {
  for (const autocomplete of ["username", "off"]) {
    const handle = {type: "text", name: "username", autocomplete, inputMode: "email", placeholder: "Visible par tous les membres"};
    assert.equal(detect.classifyDetailedField(handle), "username");
  }
  const code = {type: "text", name: "email_code", label: "Code", maxLength: 6};
  assert.equal(detect.classifyDetailedField(code), "totp");
  assert.equal(detect.classifyDetailedField({...code, deliveredCodeContext: true}), "ignore");
});

test("identity email ignores aliases and protected fields and preserves address casing", () => {
  const identity = {username: "demo", custom_fields: [
    {name: "E-mail", kind: "text", value: "  demo "},
    {name: "Email", kind: "password", value: "hidden@example.org"},
  ]};
  assert.equal(detect.parseIdentityRecord(identity).email, "");
  identity.custom_fields.push({name: "E-mail", kind: "text", value: "\u200B  Demo+Tag@example.org\u00a0 "});
  assert.equal(detect.parseIdentityRecord(identity).email, "Demo+Tag@example.org");
  assert.equal(detect.parseIdentityRecord({username: "  Team@example.org "}).email, "Team@example.org");
});

test("classifies login, password and totp fields", () => {
  const fields = [
    { type: "email", name: "user", autocomplete: "username" },
    { type: "password", name: "password", autocomplete: "current-password" },
    { type: "text", name: "otp", autocomplete: "one-time-code", maxLength: 6 },
    { type: "hidden", name: "csrf" },
  ];
  const picked = detect.pickFields(fields);
  assert.equal(picked.username.name, "user");
  assert.equal(picked.password.type, "password");
  assert.equal(picked.totp.name, "otp");
  assert.equal(detect.classifyField(fields[3]), "ignore");
});

test("French registrations keep the contact address and the two surnames distinct", () => {
  const field = { type: "text", label: "Confirmation de l’adresse électronique" };
  assert.equal(detect.classifyDetailedField(field), "email");
  assert.equal(detect.asksForEmail(field), true);
  const identity = detect.parseIdentityRecord({ custom_fields: [
    { name: "Nom d'usage", kind: "text", value: "Robin" },
    { name: "Nom de naissance", kind: "text", value: "Martin" },
  ] });
  assert.equal(identity[detect.classifyDetailedField({label:"Nom de naissance"})], "Martin");
  assert.equal(identity[detect.classifyDetailedField({label:"Nom d’usage"})], "Robin");
  assert.equal(identity[detect.classifyDetailedField({label:"Nom d’usage",autocomplete:"family-name"})], "Robin");
  assert.equal(detect.parseIdentityRecord({custom_fields:[{name:"Nom",value:"Martin"}]})["usage-name"], "");
});

test("fills a combined French name in given-name then family-name order", () => {
  const identity = detect.parseIdentityRecord({ custom_fields: [
    { name: "Prénom", value: "Anne Marie", kind: "text" },
    { name: "Nom", value: "Du Pré", kind: "text" },
  ] });
  for (const field of [
    { label: "Nom et prénom *", name: "name" },
    { placeholder: "Prénom et nom" },
    { ariaLabel: "NOM / PRÉNOM" },
    { label: "Prénom Nom" },
    { name: "nom_prenom" },
    { id: "prenom-nom" },
  ]) {
    const kind = detect.classifyDetailedField(field);
    assert.equal(kind, "full-name");
    assert.equal(identity[kind], "Anne Marie Du Pré");
  }
  assert.equal(detect.classifyDetailedField({ id: "nom", label: "Prénom" }), "given-name");
  assert.equal(detect.classifyDetailedField({ autocomplete: "family-name", label: "Nom et prénom" }), "family-name");
  assert.equal(detect.classifyDetailedField({ label: "Nom de l’entreprise" }), "organization");
});

test("signature titles are not names or email addresses", () => {
  for (const field of [
    { id: "name", ariaLabel: "Nom de la signature", autocomplete: "off" },
    { label: "Nom de votre signature e-mail" },
    { id: "signatureName", label: "Nom" },
    { name: "signature_name", placeholder: "Email signature name" },
  ]) {
    assert.equal(detect.classifyDetailedField(field), "ignore");
  }
  assert.equal(detect.classifyDetailedField({ id: "signature-author", label: "Nom de famille" }), "family-name");
  assert.equal(detect.classifyDetailedField({ label: "E-mail du signataire", type: "email" }), "email");
});

test("classifies French & English identity fields without confusing prenom and nom", () => {
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Prénom", name: "first_name" }), "given-name");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Nom", name: "last_name" }), "family-name");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Nom de famille", name: "nom" }), "family-name");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Nom complet", name: "fullname" }), "full-name");
  assert.equal(detect.classifyDetailedField({ type: "email", label: "Courriel", name: "mail" }), "email");
  assert.equal(detect.classifyDetailedField({ type: "tel", label: "Téléphone", name: "phone" }), "tel");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Société", name: "company" }), "organization");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Adresse postale", name: "street" }), "street-address");
  assert.equal(
    detect.classifyDetailedField({
      type: "text",
      inputMode: "url",
      label:
        "Adresse du site à relier Vous confirmerez le rattachement avec le mot de passe et la 2FA du site",
      placeholder: "https://mon-site.fr",
    }),
    "ignore",
  );
  assert.equal(
    detect.classifyDetailedField({
      type: "text",
      label: "Adresse du site",
      placeholder: "https://exemple.fr",
    }),
    "ignore",
  );
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Complément d'adresse", name: "addr2" }), "address-line2");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code postal", name: "zip" }), "postal-code");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Ville", name: "city" }), "city");
  assert.equal(detect.classifyDetailedField({ tagName: "select", label: "Pays", name: "country" }), "country");
});

test("classifies credit card fields including Stripe/Adyen patterns and ignores promo/search", () => {
  assert.equal(detect.classifyDetailedField({ type: "text", autocomplete: "cc-number", placeholder: "1234 1234 1234 1234" }), "cc-number");
  assert.equal(detect.classifyDetailedField({ type: "text", name: "cardnumber", placeholder: "0000 0000 0000 0000" }), "cc-number");
  assert.equal(detect.classifyDetailedField({ type: "text", placeholder: "MM / AA", name: "exp-date" }), "cc-exp");
  assert.equal(detect.classifyDetailedField({ tagName: "select", name: "exp_month", label: "Mois d'expiration" }), "cc-exp-month");
  assert.equal(detect.classifyDetailedField({ tagName: "select", name: "exp_year", label: "Année d'expiration" }), "cc-exp-year");
  assert.equal(detect.classifyDetailedField({ type: "text", name: "cvc", label: "Cryptogramme" }), "cc-csc");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Titulaire de la carte", name: "holder" }), "cc-name");
  assert.equal(detect.classifyDetailedField({ type: "text", name: "coupon", placeholder: "Code promo" }), "ignore");
  assert.equal(detect.classifyDetailedField({ type: "search", name: "q", placeholder: "Rechercher" }), "ignore");
  assert.equal(detect.isPaymentFieldKind("cc-number"), true);
  assert.equal(detect.isPaymentFieldKind("password"), false);
});

test("detects split 6-digit OTP inputs, French 6-digit labels and new-password signup fields", () => {
  assert.equal(detect.classifyDetailedField({ type: "text", autocomplete: "one-time-code", maxLength: 1 }), "totp-digit");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code à 6 chiffres", placeholder: "0 0 0 0 0 0" }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", placeholder: "000000" }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code", name: "code" }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", placeholder: "Code", maxLength: 6 }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code de connexion" }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code postal", name: "zip" }), "postal-code");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code promo", name: "promo" }), "ignore");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code de sécurité", name: "cvv" }), "cc-csc");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code NAF", name: "naf_code" }), "ignore");
  assert.equal(detect.classifyDetailedField({ type: "password", autocomplete: "new-password" }), "new-password");
  assert.equal(detect.classifyDetailedField({ type: "password", label: "Nouveau mot de passe" }), "new-password");
});

test("parseOtpAuthUri, normalizeTotpInput and matchAccountForOtp handle QR and manual Base32 secrets", () => {
  const otp = detect.parseOtpAuthUri(
    "otpauth://totp/MonApp:alice%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=MonApp&digits=6&period=30",
  );
  assert.equal(otp.issuer, "MonApp");
  assert.equal(otp.account, "alice@example.com");
  assert.equal(otp.secret, "JBSWY3DPEHPK3PXP");

  const fromManual = detect.normalizeTotpInput("jbsw y3dp ehpk 3pxp", {
    issuer: "MonApp",
    account: "alice@example.com",
  });
  assert.match(fromManual, /^otpauth:\/\/totp\/MonApp:alice%40example\.com\?secret=JBSWY3DPEHPK3PXP&issuer=MonApp$/);
  assert.equal(detect.normalizeTotpInput("not-valid!"), null);

  assert.equal(detect.isQrCandidateRect(220, 220), true);
  assert.equal(detect.isQrCandidateRect(40, 40), false);
  assert.equal(detect.isQrCandidateRect(400, 120), false);

  const picked = detect.matchAccountForOtp(
    [
      { id: "1", username: "bob@example.com" },
      { id: "2", username: "alice@example.com" },
    ],
    otp,
  );
  assert.equal(picked.id, "2");
});

test("detectFieldGroup routes email to identity in checkout forms and login in auth forms", () => {
  assert.equal(detect.detectFieldGroup("email", ["given-name", "family-name", "email", "postal-code"]), "identity");
  assert.equal(detect.detectFieldGroup("email", ["email", "password"]), "login");
  assert.equal(detect.detectFieldGroup("cc-number", ["cc-number", "cc-exp", "cc-csc"]), "card");
});

test("parseIdentityRecord splits combined addresses and maps LocalVault / 1PUX fields", () => {
  const parsed = detect.parseIdentityRecord({
    title: "Profil Demo",
    custom_fields: [
      { name: "Prénom", value: "Camille" },
      { name: "Nom", value: "Dupont" },
      { name: "E-mail", value: "camille@example.com" },
      { name: "Téléphone", value: "+33 6 00 00 00 00" },
      { name: "Organisation", value: "MonApp" },
      { name: "Adresse", value: "12 Rue de la Paix, 75002 Paris, France" },
    ],
  });
  assert.equal(parsed["given-name"], "Camille");
  assert.equal(parsed["family-name"], "Dupont");
  assert.equal(parsed["full-name"], "Camille Dupont");
  assert.equal(parsed.email, "camille@example.com");
  assert.equal(parsed["street-address"], "12 Rue de la Paix");
  assert.equal(parsed["postal-code"], "75002");
  assert.equal(parsed.city, "Paris");
  assert.equal(parsed.country, "France");
});

test("parseCardRecord & formatCardValueForField handle formats and selects", () => {
  const card = detect.parseCardRecord({
    title: "Carte Principale",
    custom_fields: [
      { name: "Nom du titulaire de la carte", value: "Camille Dupont" },
      { name: "Numéro", value: "4111222233334242" },
      { name: "N° de vérification", value: "987" },
      { name: "Date d'expiration", value: "08 / 2029" },
    ],
  });
  assert.equal(card.brand, "Visa");
  assert.equal(card.last4, "4242");
  assert.equal(card.expMonth, "08");
  assert.equal(card.expYear4, "2029");
  assert.equal(card.expYear2, "29");
  assert.equal(detect.formatCardValueForField({ placeholder: "MM/AA" }, card, "cc-exp"), "08/29");
  assert.equal(detect.formatCardValueForField({ placeholder: "MM / AA" }, card, "cc-exp"), "08 / 29");
  assert.equal(detect.formatCardValueForField({ placeholder: "MM/AAAA" }, card, "cc-exp"), "08/2029");
  for (const [field, expected] of [
    [{ placeholder: "MM / AA", maxLength: 7 }, "08 / 29"],
    [{ label: "Date (MM/AA)", maxLength: 7 }, "08/29"],
    [{ placeholder: "MM / YYYY", maxLength: 7 }, "08/2029"],
    [{ placeholder: "MM/AAAA", maxLength: 5 }, "08/29"],
    [{ placeholder: "MMYY", maxLength: 4 }, "0829"],
    [{ placeholder: "MM-YY" }, "08-29"],
    [{ maxLength: 6 }, "082029"],
    [{ ariaLabel: "Expiration MM / AAAA" }, "08 / 2029"],
    [{ type: "month" }, "2029-08"],
  ]) assert.equal(detect.formatCardValueForField(field, card, "cc-exp"), expected);
  assert.equal(detect.formatCardValueForField({ placeholder: "AA" }, card, "cc-exp-year"), "29");
  assert.equal(detect.formatCardValueForField({ placeholder: "AAAA" }, card, "cc-exp-year"), "2029");
  assert.equal(detect.formatCardValueForField({ maxLength: 16 }, card, "cc-number"), "4111222233334242");
  assert.equal(detect.formatCardValueForField({ maxLength: 19 }, card, "cc-number"), "4111 2222 3333 4242");

  const monthOpts = [
    { value: "", text: "Mois" },
    { value: "8", text: "08 - Août" },
  ];
  assert.equal(detect.matchSelectOption(monthOpts, card.expMonth, "cc-exp-month"), "8");

  const countryOpts = [
    { value: "BE", text: "Belgique" },
    { value: "FR", text: "France" },
  ];
  assert.equal(detect.matchSelectOption(countryOpts, "France", "country"), "FR");
  assert.equal(detect.matchSelectOption(countryOpts, "FR", "country"), "FR");
});

test("generateSmartPassword supports random, memorable and PIN modes", () => {
  const rnd = detect.generateSmartPassword({ mode: "random", length: 24, digits: true, symbols: true });
  assert.equal(rnd.length, 24);
  const restricted = detect.generateSmartPassword({ allowedSymbols: "!@" });
  assert.ok(/^[A-Za-z0-9!@]+$/.test(restricted) && /[!@]/.test(restricted));
  const mem = detect.generateSmartPassword({ mode: "memorable", words: 4, digits: true });
  assert.equal(mem.split("-").length, 4);
  const pin = detect.generateSmartPassword({ mode: "pin", length: 6 });
  assert.match(pin, /^\d{6}$/);
});

test("registrable domain stays on the public suffix boundary", () => {
  assert.equal(detect.registrableDomain("gist.github.com", RULES), "github.com");
  assert.equal(detect.registrableDomain("www.example.co.uk", RULES), "example.co.uk");
  assert.equal(detect.registrableDomain("foo.github.io", RULES), "foo.github.io");
  assert.equal(detect.registrableDomain("a.b.github.io", RULES), "b.github.io");
  assert.equal(detect.registrableDomain("foo.bar.ck", RULES), "foo.bar.ck");
  assert.equal(detect.registrableDomain("www.ck", RULES), "www.ck");
});

test("autosubmit stops for captcha, signup and empty required fields", () => {
  assert.equal(detect.shouldAutoSubmit({ enabled: true, signup: false, captcha: false, emptyRequired: false }), true);
  assert.equal(detect.shouldAutoSubmit({ enabled: true, captcha: true }), false);
  assert.equal(detect.shouldAutoSubmit({ enabled: true, signup: true }), false);
  assert.equal(detect.shouldAutoSubmit({ enabled: true, emptyRequired: true }), false);
  assert.equal(detect.shouldAutoSubmit({ enabled: false }), false);
  assert.equal(detect.isSignup("Créer un compte"), true);
  assert.equal(detect.hasCaptcha("g-recaptcha"), true);
  assert.equal(detect.isSubmitLabel("Suivant"), true);
  assert.equal(detect.isSubmitLabel("Sign in"), true);
  assert.equal(detect.isSubmitLabel("S'inscrire"), false);
});

test("cross-origin frames are refused and the remembered item expires", () => {
  assert.equal(detect.inCrossOriginFrame(true, "https://a.test", null), true);
  assert.equal(detect.inCrossOriginFrame(false, "https://a.test", "https://a.test"), false);
  assert.equal(detect.inCrossOriginFrame(false, "https://a.test", "https://b.test"), true);

  // Same-site subdomain auth iframes (e.g. idmsa.apple.com inside secure9.store.apple.com) are allowed
  assert.equal(
    detect.isForeignLoginFrame(
      true,
      "https://idmsa.apple.com",
      "",
      ["https://secure9.store.apple.com"],
      RULES,
    ),
    false,
  );
  assert.equal(
    detect.isForeignLoginFrame(
      true,
      "https://idmsa.apple.com",
      "",
      ["https://www.icloud.com"],
      RULES,
    ),
    false,
  );
  // Any untrusted ancestor or HTTP downgrade is strictly refused
  assert.equal(
    detect.isForeignLoginFrame(
      true,
      "https://idmsa.apple.com",
      "",
      ["https://secure9.store.apple.com", "https://evil.example"],
      RULES,
    ),
    true,
  );
  assert.equal(
    detect.isForeignLoginFrame(
      true,
      "https://idmsa.apple.com",
      "",
      ["http://store.apple.com"],
      RULES,
    ),
    true,
  );
  assert.equal(
    detect.isForeignLoginFrame(
      true,
      "https://tracker.example",
      "",
      ["https://bank.example"],
      RULES,
    ),
    true,
  );
  assert.equal(detect.isForeignLoginFrame(true, "https://idmsa.apple.com", "", [], RULES), true);
  // Multi-label public suffix (co.uk) must never match across unrelated domains, nor before PSL loads
  assert.equal(
    detect.isForeignLoginFrame(true, "https://bank.co.uk", "", ["https://evil.co.uk"], RULES),
    true,
  );
  assert.equal(
    detect.isForeignLoginFrame(true, "https://bank.co.uk", "", ["https://evil.co.uk"], ""),
    true,
  );
  assert.equal(
    detect.isForeignLoginFrame(
      true,
      "https://idmsa.apple.com",
      "",
      ["https://secure9.store.apple.com"],
      "",
    ),
    true,
  );

  const pending = detect.remember("item-1", 1_000);
  assert.equal(detect.readRemembered(pending, 1_000 + detect.PENDING_MS), "item-1");
  assert.equal(detect.readRemembered(pending, 1_001 + detect.PENDING_MS), null);
});

test("recovery codes parser, page extractor, password strength and TOTP formatter", () => {
  const fromText = detect.parseRecoveryCodes("AA111-BB222\nCC333-DD444\nAA111-BB222");
  assert.equal(fromText.length, 2);
  assert.deepEqual(fromText[0], { code: "AA111-BB222", used: false });

  const json = detect.serializeRecoveryCodes([{ code: "AA111-BB222", used: true }]);
  assert.deepEqual(detect.parseRecoveryCodes(json), [{ code: "AA111-BB222", used: true }]);

  const sampleCandidates = [
    "Copier les codes",
    "AA111-BB222",
    "CC333-DD444",
    "EE555-FF666",
    "GG777-HH888",
    "JJ999-KK000",
    "2026-12-09",
  ];
  assert.equal(
    detect.extractRecoveryCodesFromCandidates("Page normale sans contexte", sampleCandidates).length,
    0,
  );
  const extracted = detect.extractRecoveryCodesFromCandidates(
    "2FA activée. Conservez ces codes de secours en lieu sûr.",
    sampleCandidates,
  );
  assert.equal(extracted.length, 5);
  assert.equal(extracted[0].code, "AA111-BB222");

  // Must never mistake repository crate names, kebab-case tags or Title-Case text for 2FA recovery codes
  const repoFalsePositives = [
    "vault-mcp",
    "vault-cli",
    "vault-ffi",
    "Lire-moi",
    "open-source",
    "local-first",
  ];
  assert.equal(
    detect.extractRecoveryCodesFromCandidates(
      "LocalVault gère les codes de secours 2FA.",
      repoFalsePositives,
    ).length,
    0,
  );

  // Must reject non-random batches sharing the same 4-char prefix
  assert.equal(
    detect.extractRecoveryCodesFromCandidates("Codes de secours", [
      "item1-a123",
      "item1-b456",
      "item1-c789",
      "item1-d012",
    ]).length,
    0,
  );

  // Must still detect real GitHub hex 5-5, Google numeric 4-4 and ALL-CAPS 4-4-4 batches
  const githubHex = detect.extractRecoveryCodesFromCandidates("Recovery codes", [
    "a1b2c-d3e4f",
    "9f8e7-6d5c4",
    "12345-67890",
    "0a1b2-3c4d5",
  ]);
  assert.equal(githubHex.length, 4);

  const googleDigits = detect.extractRecoveryCodesFromCandidates("Backup codes", [
    "1234 5678",
    "8765 4321",
    "2468 1357",
    "9012 3456",
  ]);
  assert.equal(googleDigits.length, 4);

  const upperGroups = detect.extractRecoveryCodesFromCandidates("Emergency codes", [
    "ABCD-EFGH-IJKL",
    "MNOP-QRST-UVWX",
    "YZAB-CDEF-GHIJ",
    "KLMN-OPQR-STUV",
  ]);
  assert.equal(upperGroups.length, 4);

  const multilinePre = detect.extractRecoveryCodesFromCandidates("Codes de secours", [
    "a1b2c-d3e4f\n9f8e7-6d5c4\n12345-67890\n0a1b2-3c4d5\n5e6f7-8a9b0\n2c3d4-5e6f7",
  ]);
  assert.equal(multilinePre.length, 6);

  assert.equal(detect.formatTotpDisplay("222050"), "222 • 050");
  assert.equal(detect.evaluatePasswordStrength("Ab3!kL9@mN2#pQ5$").label, "Fort");
  assert.equal(detect.evaluatePasswordStrength("abc").label, "Faible");
});

test("rankLoginMatchesForQuery prioritizes typed username prefix over older entries", () => {
  const matches = [
    { id: "1", title: "MonSite", username: "alex@example.com" },
    { id: "2", title: "MonSite Pro", username: "team.giu@example.com" },
    { id: "3", title: "MonSite", username: "giulia@example.com" },
    { id: "4", title: "Giu Admin", username: "admin@example.com" },
  ];

  assert.deepEqual(
    detect.rankLoginMatchesForQuery(matches, "").map((m) => m.id),
    ["4", "1", "3", "2"],
  );
  assert.deepEqual(
    detect.rankLoginMatchesForQuery(matches, "giu").map((m) => m.id),
    ["3", "2", "4"],
  );
  assert.deepEqual(
    detect.rankLoginMatchesForQuery(matches, "GIULIA@EXAMPLE.COM").map((m) => m.id),
    ["3"],
  );
  assert.deepEqual(detect.rankLoginMatchesForQuery(matches, "zzz"), []);
});

test("compareFavoritesFirstAlphabetically places favorites at top then sorts A-Z", () => {
  const profiles = [
    { id: "1", title: "Zoe", favorite: true },
    { id: "2", title: "Alice", favorite: false },
    { id: "3", title: "Bruno", favorite: true },
    { id: "4", title: "Claire", favorite: false },
  ];
  assert.deepEqual(
    profiles.slice().sort(detect.compareFavoritesFirstAlphabetically).map((p) => p.id),
    ["3", "1", "2", "4"],
  );
  assert.deepEqual(
    detect.rankLoginMatchesForQuery(profiles, "").map((p) => p.id),
    ["3", "1", "2", "4"],
  );
});

test("split birth date parsing, field classification and select matching work for French/English forms", () => {
  assert.deepEqual(detect.parseBirthDate("1992-07-05"), { day: "05", month: "07", year: "1992" });
  assert.deepEqual(detect.parseBirthDate("05/07/1992"), { day: "05", month: "07", year: "1992" });
  assert.deepEqual(detect.parseBirthDate("5 juillet 1992"), { day: "05", month: "07", year: "1992" });

  assert.equal(
    detect.classifyDetailedField({ tagName: "select", label: "Jour", ariaLabel: "Jour" }),
    "bday-day",
  );
  assert.equal(
    detect.classifyDetailedField({ tagName: "select", label: "Mois", ariaLabel: "Mois" }),
    "bday-month",
  );
  assert.equal(
    detect.classifyDetailedField({ tagName: "select", label: "Année", ariaLabel: "Année" }),
    "bday-year",
  );
  // Card expiry selects must stay card fields, never birth date fields.
  assert.equal(
    detect.classifyDetailedField({ tagName: "select", name: "exp_month", label: "Mois d'expiration" }),
    "cc-exp-month",
  );
  assert.equal(
    detect.classifyDetailedField({ tagName: "select", name: "exp_year", label: "Année d'expiration" }),
    "cc-exp-year",
  );

  const identity = detect.parseIdentityRecord({
    custom_fields: [{ name: "Date de naissance", value: "05/07/1992" }],
  });
  assert.equal(identity["bday-day"], "05");
  assert.equal(identity["bday-month"], "07");
  assert.equal(identity["bday-year"], "1992");

  assert.equal(
    detect.matchSelectOption([{ value: "5", text: "5" }, { value: "15", text: "15" }], "05", "bday-day"),
    "5",
  );
  assert.equal(
    detect.matchSelectOption(
      [{ value: "jun", text: "Juin" }, { value: "jul", text: "Juillet" }],
      "07",
      "bday-month",
    ),
    "jul",
  );
  assert.equal(
    detect.matchSelectOption(
      [{ value: "1991", text: "1991" }, { value: "1992", text: "1992" }],
      "1992",
      "bday-year",
    ),
    "1992",
  );
});

test("compareItemsAlphabetically groups domain variants and sorts usernames ascending A-Z", () => {
  const entries = [
    { id: "1", title: "Example", username: "zoe@example.com" },
    { id: "2", title: "www.example.com", username: "claire@example.com" },
    { id: "3", title: "example.com", username: "alex@example.com" },
    { id: "4", title: "https://www.example.com/", username: "bruno@example.com" },
  ];
  assert.deepEqual(
    entries.slice().sort(detect.compareItemsAlphabetically).map((e) => e.id),
    ["3", "4", "2", "1"],
  );
  assert.deepEqual(
    detect.rankLoginMatchesForQuery(entries, "").map((e) => e.id),
    ["3", "4", "2", "1"],
  );
});

test("login suggestions rank saved pages before role hints, favorites and recency", () => {
  const origin = "https://portal.example.org";
  const recent = { id: "recent", username: "aaa@example.org", favorite: true, _recentScore: 2, urls: [origin] };
  const hint = { id: "hint", username: "admin@example.org", urls: [origin + "/login"] };
  const area = { id: "area", username: "owner", urls: ["invalid", origin + "/admin/"] };
  const exact = { id: "exact", username: "user", urls: [origin + "/admin/login/?from=home"] };
  const rank = (items, path, query = "", preferred = "") =>
    detect.rankLoginMatchesForQuery(items, query, preferred, origin + path).map(row => row.id);
  const items = [recent, hint, area, exact];
  assert.deepEqual(rank(items, "/admin/login?next=/other#test"), ["exact", "area", "hint", "recent"]);
  assert.deepEqual(rank(items, "/admin/login", "aaa"), ["recent"]);
  assert.equal(rank(items, "/admin/login", "", recent.username)[0], "recent");
  for (const path of ["/", "/administer", "/public?next=/admin", "/login#admin"]) {
    assert.equal(rank([recent, area, exact], path)[0], "recent");
  }
  const sharedLogin = [recent, hint].map(item => ({...item, urls: [origin + "/admin/login"]}));
  assert.deepEqual(rank(sharedLogin, "/admin/login"), ["hint", "recent"]);
  assert.deepEqual(rank(sharedLogin, "/admin/login", "", recent.username), ["recent", "hint"]);
  const owner = {...hint, id:"owner", username:"owner@example.org", urls:[origin]};
  const byHint = path => detect.rankLoginMatchesForQuery([recent, owner], "", "", origin + path, owner.username)[0].id;
  assert.equal(byHint("/admin/login"), "owner");
  assert.equal(byHint("/login"), "recent");
  assert.equal(detect.rankLoginMatchesForQuery([sharedLogin[0], hint], "", "", origin + "/admin/login", hint.username)[0].id, "hint");
  const unrelated = {...recent, urls: ["https://other.example.org/admin/login", origin + "/administer", "http://portal.example.org/admin"]};
  assert.equal(rank([unrelated, hint], "/admin/login")[0], "hint");
  assert.equal(rank([recent, {...area, title:"Site Admin", urls:[]}], "/admin/login")[0], "area");
});

test("rankLoginMatchesForQuery puts active-tab and domain-recent logins first", () => {
  const entries = [
    { id: "alpha", title: "www.example.com", username: "aaa@example.com", _recentScore: 0, _recentAt: 0 },
    { id: "domain-recent", title: "Example", username: "zzz@example.com", _recentScore: 1, _recentAt: 200 },
    { id: "tab-recent", title: "Example", username: "mmm@example.com", _recentScore: 2, _recentAt: 100 },
    { id: "beta", title: "www.example.com", username: "bbb@example.com", _recentScore: 0, _recentAt: 0 },
  ];
  assert.deepEqual(
    detect.rankLoginMatchesForQuery(entries, "").map((e) => e.id),
    ["tab-recent", "domain-recent", "alpha", "beta"],
  );
});

test("rankLoginMatchesForQuery sorts multi-subdomain site logins alphabetically by username and lifts displayed account", () => {
  const entries = [
    { id: "admin-spa", title: "admin.example.com", username: "spa@example.org" },
    { id: "login-bx", title: "login.example.com", username: "bordeaux@example.org" },
    { id: "admin-ant", title: "admin.example.com", username: "alex@example.org" },
    { id: "login-com", title: "login.example.com", username: "contact@example.org" },
    { id: "login-res", title: "login.example.com", username: "reservation@example.org" },
  ];
  assert.deepEqual(
    detect.rankLoginMatchesForQuery(entries, "").map((e) => e.id),
    ["admin-ant", "login-bx", "login-com", "login-res", "admin-spa"],
  );
  assert.deepEqual(
    detect.rankLoginMatchesForQuery(entries, "", "reservation@example.org").map((e) => e.id),
    ["login-res", "admin-ant", "login-bx", "login-com", "admin-spa"],
  );
});

test("pickLoginPairForField pairs clicked modal email with password directly below instead of header form", () => {
  const headerEmail = {
    type: "email",
    name: "header_email",
    element: { id: "header-email" },
    rect: { top: 10, bottom: 42, left: 700, right: 860 },
  };
  const headerPass = {
    type: "password",
    name: "header_pass",
    element: { id: "header-pass" },
    rect: { top: 10, bottom: 42, left: 870, right: 1030 },
  };
  const modalEmail = {
    type: "text",
    name: "email",
    placeholder: "Adresse e-mail ou numéro de tél.",
    element: { id: "modal-email" },
    rect: { top: 220, bottom: 272, left: 400, right: 760 },
  };
  const modalPass = {
    type: "password",
    name: "pass",
    placeholder: "Mot de passe",
    element: { id: "modal-pass" },
    rect: { top: 288, bottom: 340, left: 400, right: 760 },
  };
  const allControls = [headerEmail, headerPass, modalEmail, modalPass];

  const fromTop = detect.pickLoginPairForField(allControls, modalEmail.element);
  assert.equal(fromTop.username.element.id, "modal-email");
  assert.equal(fromTop.password.element.id, "modal-pass");

  const fromBottom = detect.pickLoginPairForField(allControls, modalPass.element);
  assert.equal(fromBottom.username.element.id, "modal-email");
  assert.equal(fromBottom.password.element.id, "modal-pass");
});

test("isSignupContext allows login modals with a secondary Create Account button but blocks real signup forms", () => {
  assert.equal(
    detect.isSignupContext({
      text: "Se connecter\nMot de passe oublié ?\nou\nCréer un compte",
      hasLoginSubmit: true,
      passwordCount: 1,
      hasNewPassword: false,
    }),
    false,
  );
  assert.equal(
    detect.isSignupContext({
      text: "Créer un compte",
      hasLoginSubmit: true,
      passwordCount: 2,
      hasNewPassword: false,
    }),
    true,
  );
  assert.equal(
    detect.isSignupContext({
      text: "Nouveau mot de passe",
      hasLoginSubmit: true,
      passwordCount: 1,
      hasNewPassword: true,
    }),
    true,
  );
  assert.equal(
    detect.isSignupContext({
      text: "Inscription\nCréer un compte",
      hasLoginSubmit: false,
      passwordCount: 1,
      hasNewPassword: false,
    }),
    true,
  );
});

test("partitionOtpAccounts excludes accounts that already have 2FA from primary suggestions and isolates them for replacement", () => {
  const accounts = [
    { id: "a1", title: "MonApp", username: "alice@example.com", has_totp: true, _fromDomainMatch: true },
    { id: "a2", title: "MonApp", username: "bob@example.com", has_totp: false, _fromDomainMatch: true },
    { id: "a3", title: "MonApp Pro", username: "alice@example.com", has_totp: false, _fromDomainMatch: false },
  ];
  const otp = { issuer: "MonApp", account: "alice@example.com" };
  const part = detect.partitionOtpAccounts(accounts, otp);

  assert.deepEqual(
    part.withoutTotp.map((a) => a.id),
    ["a3", "a2"],
  );
  assert.deepEqual(
    part.withTotp.map((a) => a.id),
    ["a1"],
  );
  assert.equal(part.bestWithoutTotp?.id, "a3");
  assert.equal(part.exactWithTotp?.id, "a1");
  assert.equal(detect.matchAccountForOtp(accounts, otp)?.id, "a3");

  // When every matching account already has 2FA, bestWithoutTotp stays null (never auto-overwrite)
  const allEquipped = [
    { id: "b1", title: "MonApp", username: "alice@example.com", has_totp: true },
    { id: "b2", title: "MonApp", username: "bob@example.com", has_totp: true },
  ];
  const partAll = detect.partitionOtpAccounts(allEquipped, otp);
  assert.equal(partAll.withoutTotp.length, 0);
  assert.equal(partAll.bestWithoutTotp, null);
  assert.equal(partAll.exactWithTotp?.id, "b1");
});

test("classifyDetailedField detects French & English 2FA confirmation inputs and isTotpConfirmLabel matches advance buttons", () => {
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Entrez le code" }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", placeholder: "Entrer le code" }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", ariaLabel: "Saisissez le code" }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code de confirmation" }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Enter the code" }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code d'authentification", maxLength: 16 }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code promo" }), "ignore");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Code postal" }), "postal-code");

  assert.equal(detect.isTotpConfirmLabel("Suivant"), true);
  assert.equal(detect.isTotpConfirmLabel("Connexion"), true);
  assert.equal(detect.isTotpConfirmLabel("Se connecter"), true);
  assert.equal(detect.isTotpConfirmLabel("Valider"), true);
  assert.equal(detect.isTotpConfirmLabel("Confirmer"), true);
  assert.equal(detect.isTotpConfirmLabel("Vérifier le code"), true);
  assert.equal(detect.isTotpConfirmLabel("Activer"), true);
  assert.equal(detect.isTotpConfirmLabel("Next"), true);
  assert.equal(detect.isTotpConfirmLabel("Verify"), true);
  assert.equal(detect.isTotpConfirmLabel("Code de secours"), false);
  assert.equal(detect.isTotpConfirmLabel("Annuler"), false);
  assert.equal(detect.isTotpConfirmLabel("Précédent"), false);
  assert.equal(detect.isTotpConfirmLabel("Renvoyer le code"), false);
  assert.equal(detect.isTotpConfirmLabel("Back"), false);

  // Standalone obfuscated input inside an unmistakable 2FA modal
  assert.equal(
    detect.hasTotpModalContext(
      "Obtenir votre code dans votre application d'authentification Entrez le code à 6 chiffres généré par votre application d'authentification.",
    ),
    true,
  );
  assert.equal(detect.hasTotpModalContext("Inscrivez-vous à notre newsletter"), false);
  assert.equal(
    detect.classifyDetailedField({ type: "text", id: ":r1a:", totpModalContext: true }),
    "totp",
  );
  assert.equal(
    detect.classifyDetailedField({ type: "email", label: "Email", totpModalContext: true }),
    "email",
  );
});

test("matchDisplayedIdentityToEntry promotes the displayed profile in password-only modals", () => {
  const entries = [
    { id: "1", title: "Facebook", username: "contact@agency-example.com", favorite: true },
    { id: "2", title: "facebook.com", username: "alice@martin.example", favorite: false },
    { id: "3", title: "www.facebook.com", username: "comm@other-example.com", favorite: false },
  ];

  // Displayed full name in a re-auth modal matches the owner's email tokens
  const matched = detect.matchDisplayedIdentityToEntry(entries, ["Alice Martin", "Mot de passe"]);
  assert.equal(matched?.id, "2");

  // Ranking promotes the matched username ahead of favorites and alphabetical order
  const ranked = detect.rankLoginMatchesForQuery(entries, "", matched.username);
  assert.equal(ranked[0].id, "2");

  // Generic site headings must not cause false positives via item titles
  assert.equal(
    detect.matchDisplayedIdentityToEntry(entries, ["Facebook", "Connexion ou inscription"]),
    null,
  );

  // Ambiguous tie across two matching accounts returns null instead of guessing
  const tiedEntries = [
    { id: "a", title: "Site", username: "alice@home.example" },
    { id: "b", title: "Site", username: "alice@work.example" },
  ];
  assert.equal(detect.matchDisplayedIdentityToEntry(tiedEntries, ["Alice"]), null);

  // Explicit email displayed in the modal matches directly
  assert.equal(
    detect.matchDisplayedIdentityToEntry(entries, ["comm@other-example.com"])?.id,
    "3",
  );

  // Standalone re-auth password confirmation dialog (1 password field) is current password, not new-password
  assert.equal(
    detect.classifyDetailedField({
      type: "password",
      name: "password_confirm",
      label: "Veuillez confirmer votre mot de passe",
      siblingPasswordCount: 1,
    }),
    "password",
  );
  // Multi-field password change / signup form with confirm still classifies as new-password
  assert.equal(
    detect.classifyDetailedField({
      type: "password",
      name: "password_confirm",
      label: "Confirmer le mot de passe",
      siblingPasswordCount: 2,
    }),
    "new-password",
  );
});

test("signup form maps username + identity fields together and parseIdentityRecord extracts pseudo", () => {
  const fields = [
    { id: "handle", type: "text", label: "Identifiant", placeholder: "mon-identifiant" },
    { id: "first", type: "text", label: "Prénom" },
    { id: "last", type: "text", label: "Nom" },
    { id: "mail", type: "email", label: "E-mail", placeholder: "vous@exemple.fr" },
    { id: "pw", type: "password", label: "Mot de passe", siblingPasswordCount: 2 },
    { id: "pw2", type: "password", label: "Confirmer le mot de passe", siblingPasswordCount: 2 },
  ];

  const structured = detect.pickStructuredFields(fields);
  assert.equal(structured.identity.username?.id, "handle");
  assert.equal(structured.identity["given-name"]?.id, "first");
  assert.equal(structured.identity["family-name"]?.id, "last");
  assert.equal(structured.identity.email?.id, "mail");
  assert.equal(structured.login.password?.id, "pw");
  assert.equal(structured.login.newPasswords[0]?.id, "pw2");

  const record = detect.parseIdentityRecord({
    title: "MonApp",
    username: "",
    custom_fields: [
      { name: "Identifiant / Pseudo", value: "monapp-studio" },
      { name: "Prénom", value: "Camille" },
      { name: "Nom", value: "Martin" },
      { name: "E-mail", value: "camille@exemple.fr" },
    ],
  });
  assert.equal(record.username, "monapp-studio");
  assert.equal(record["given-name"], "Camille");
  assert.equal(record["family-name"], "Martin");
  assert.equal(record.email, "camille@exemple.fr");

  // Non-email item.username maps to username, never pollutes email
  const fallbackRecord = detect.parseIdentityRecord({
    title: "Profil",
    username: "camille_dev",
    custom_fields: [{ name: "Prénom", value: "Camille" }],
  });
  assert.equal(fallbackRecord.username, "camille_dev");
  assert.equal(fallbackRecord.email, "");

  // Generated signup password meets all common complexity rules
  const pwd = detect.generateSmartPassword({ mode: "random", length: 20, digits: true, symbols: true });
  assert.ok(pwd.length >= 20);
  assert.ok(/[a-z]/.test(pwd));
  assert.ok(/[A-Z]/.test(pwd));
  assert.ok(/[0-9]/.test(pwd));
  assert.ok(/[^a-zA-Z0-9]/.test(pwd));

  // Eye-toggled French password inputs (type="text") still classify as password / new-password
  assert.equal(
    detect.classifyDetailedField({ type: "text", label: "Mot de passe", siblingPasswordCount: 2 }),
    "password",
  );
  assert.equal(
    detect.classifyDetailedField({
      type: "text",
      label: "Confirmer le mot de passe",
      siblingPasswordCount: 2,
    }),
    "new-password",
  );
});

test("partitionOtpAccounts refuses ambiguous guesses and manual TOTP setup extraction requires 2FA context", () => {
  // Multiple accounts on the same site (e.g. Facebook) without exact username match -> NO confident guess
  const fbAccounts = [
    { id: "fb1", title: "Facebook", username: "alice@example.com", has_totp: false, _fromDomainMatch: true },
    { id: "fb2", title: "Facebook", username: "pro@example.com", has_totp: false, _fromDomainMatch: true },
  ];
  const ambiguous = detect.partitionOtpAccounts(fbAccounts, { issuer: "Facebook", account: "" });
  assert.equal(ambiguous.confidentWithoutTotp, null);

  // Exact username match picks the right account with certainty
  const exact = detect.partitionOtpAccounts(fbAccounts, { issuer: "Facebook", account: "pro@example.com" });
  assert.equal(exact.confidentWithoutTotp?.id, "fb2");

  // Single domain match with non-contradicting account is confident
  const single = detect.partitionOtpAccounts(
    [{ id: "s1", title: "MonApp", username: "camille@example.com", has_totp: false, _fromDomainMatch: true }],
    { issuer: "MonApp", account: "" },
  );
  assert.equal(single.confidentWithoutTotp?.id, "s1");

  // Non-domain issuer-only match without exact username is NEVER confident
  const issuerOnly = detect.partitionOtpAccounts(
    [{ id: "s2", title: "MonApp", username: "other@example.com", has_totp: false, _fromDomainMatch: false }],
    { issuer: "MonApp", account: "" },
  );
  assert.equal(issuerOnly.confidentWithoutTotp, null);

  // 2FA setup detection vs normal 2FA login prompt
  assert.equal(
    detect.isOtpSetupContext("Sécurisez votre compte Scannez ce QR code Clé manuelle", true),
    true,
  );
  assert.equal(
    detect.isOtpSetupContext("Connexion · Entrez le code à 6 chiffres de votre application", false),
    false,
  );

  // Manual Base32 secret extraction works on 2FA setup pages (even wrapped across lines)
  const extracted = detect.extractManualTotpFromCandidates(
    ["JBSWY3DPEHPK3PXP\nJBSWY3DPEHPK3PXP"],
    {
      pageText: "Sécurisez votre compte · Clé manuelle (à copier dans votre application)",
      issuer: "MonApp",
      account: "",
    },
  );
  assert.equal(extracted?.secret, "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP");

  // Refuses extraction when not on a 2FA setup page
  const ignored = detect.extractManualTotpFromCandidates(
    ["JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP"],
    {
      pageText: "Tableau de bord · Paramètres API",
      issuer: "MonApp",
      account: "",
    },
  );
  assert.equal(ignored, null);
});

test("repository text mentioning 2FA is not a manual authenticator setup", () => {
  for (const pageText of [
    "GitHub · README · Passwords, passkeys and 2FA codes",
    "Two-factor authentication is supported by this extension.",
    "Enter the 6-digit code from your authenticator",
  ]) {
    assert.equal(
      detect.extractManualTotpFromCandidates(
        ["localvault-browser-extension", "automatic verification codes"],
        { pageText, issuer: "github.com" },
      ),
      null,
    );
  }
});

test("finds a generated API key and ignores ordinary text", () => {
  const openRouter = "sk-or-v1-45e0c8f1a2b34d5e6f708192a3b4c5d6e7f8091a";
  assert.equal(detect.findApiToken(openRouter, ""), openRouter);
  assert.equal(detect.findApiToken(`Clé : ${openRouter}`, "Votre nouvelle clé"), openRouter);
  assert.equal(detect.findApiToken("bonjour le monde", "clé api"), "");
  const cloudflare = "YQSn-xWAQiiEh9qM58wZNnyQS7FUdoqGIUAbrh7T";
  assert.equal(detect.findApiToken(cloudflare, "Votre jeton API"), cloudflare);
  assert.equal(detect.findApiToken(cloudflare, "Clé API"), cloudflare);
  assert.equal(detect.findApiToken(cloudflare, "Votre clé"), cloudflare);
  assert.equal(detect.findApiToken(cloudflare, "Bienvenue sur le tableau de bord"), "");
  assert.equal(detect.findApiToken("550e8400-e29b-41d4-a716-446655440000", "api token"), "");
  assert.equal(detect.findApiToken(`ghp_${"a".repeat(36)}`, ""), `ghp_${"a".repeat(36)}`);
  assert.equal(detect.findApiToken("AKIAIOSFODNN7EXAMPLE", "compte"), "AKIAIOSFODNN7EXAMPLE");
});

test("inferBrandTitleFromUrl handles PaaS hosts, multi-part TLDs, known brands and compound names", () => {
  assert.equal(
    detect.inferBrandTitleFromUrl("https://lightframe.demo-templates.workers.dev/"),
    "LightFrame",
  );
  assert.equal(detect.inferBrandTitleFromUrl("https://app.mon-projet.vercel.app/login"), "Mon Projet");
  assert.equal(detect.inferBrandTitleFromUrl("https://dash.cloudflare.com/"), "Cloudflare");
  assert.equal(detect.inferBrandTitleFromUrl("https://app.github.com/login"), "GitHub");
  assert.equal(detect.inferBrandTitleFromUrl("https://auth.example-shop.co.uk/signin"), "Example Shop");
  assert.equal(detect.inferBrandTitleFromUrl("https://localvault.app"), "LocalVault");
  assert.equal(detect.inferBrandTitleFromUrl("http://localhost:5173/"), "Localhost");
  assert.equal(detect.inferBrandTitleFromUrl(""), "");
});






test("a street field labeled 'Numéro et nom de voie' is an address, not a family name", () => {
  assert.equal(
    detect.classifyDetailedField({
      type: "text",
      label: "Numéro et nom de voie, ou lieu-dit Exemple : 12 Main Street",
      name: "dossier[champs_public_attributes][5618576][street_address]",
    }),
    "street-address",
  );
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Nom", name: "nom" }), "family-name");
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Lieu-dit", name: "lieu" }), "street-address");
});

test("city takes precedence over an address prefix and never guesses a building", () => {
  assert.equal(detect.classifyDetailedField({name:"address.city",label:"Ville"}), "city");
  const fields = [{ name:"Adresse", value:"12 rue Exemple, Résidence Bleue, France" }];
  assert.equal(detect.parseIdentityRecord({custom_fields:fields}).city, "");
  fields[0].value = "12 rue Exemple, Résidence Bleue, 75001, France";
  assert.equal(detect.parseIdentityRecord({custom_fields:fields}).city, "");
  fields[0].value = "12 rue Exemple, Paris, 75001, France";
  assert.equal(detect.parseIdentityRecord({custom_fields:fields}).city, "Paris");
  fields[0].value = "12 rue Exemple, Résidence Bleue, 69001 Lyon, France";
  assert.equal(detect.parseIdentityRecord({custom_fields:fields}).city, "Lyon");
  fields.push({name:"Ville",value:"Paris"});
  assert.equal(detect.parseIdentityRecord({custom_fields:fields}).city, "Paris");
});

test("masked card codes and network selectors respect explicit login hints", () => {
  const masked = {type:"password",label:"Cryptogramme visuel"};
  assert.equal(detect.classifyDetailedField(masked), "cc-csc");
  assert.equal(detect.classifyDetailedField({...masked,autocomplete:"current-password"}), "password");
  assert.equal(detect.classifyDetailedField({tagName:"select",label:"Type de carte"}), "cc-type");
  assert.equal(detect.matchSelectOption([{text:"Mastercard",value:"02"}],"mc","cc-type"),"02");
});

test("parseIdentityRecord reads UK, Canadian and Dutch postcodes from a combined address", () => {
  const uk = detect.parseIdentityRecord({
    custom_fields: [{ name: "Adresse", value: "27 Old Gloucester St, London, London, WC1N 3AX, gb" }],
  });
  assert.equal(uk["street-address"], "27 Old Gloucester St");
  assert.equal(uk["postal-code"], "WC1N 3AX");
  assert.equal(uk.city, "London");
  assert.equal(uk.country, "gb");
  const ca = detect.parseIdentityRecord({ custom_fields: [{ name: "Address", value: "1 Main St, Toronto, M5V 2T6, Canada" }] });
  assert.equal(ca["postal-code"], "M5V 2T6");
  const nl = detect.parseIdentityRecord({ custom_fields: [{ name: "Address", value: "Damrak 1, 1012 LG, Amsterdam" }] });
  assert.equal(nl["postal-code"], "1012 LG");
  assert.equal(nl.city, "Amsterdam");
});

test("does not take the name of an app, project or product for a family name", () => {
  for (const label of ["Nom de l'application", "Nom du projet", "Nom du produit", "Nom de l'équipe", "Nom du fichier"]) {
    assert.equal(detect.classifyDetailedField({ type: "text", label }), "ignore", label);
  }
  assert.equal(detect.classifyDetailedField({ type: "text", label: "Nom" }), "family-name");
});

test("image challenges override code hints without excluding authenticator or QR setup fields", () => {
  const field = { type: "text", name: "code", autocomplete: "one-time-code" };
  for (const hints of [
    { id: "form:captchaCode" }, { name: "verification_captcha" }, { captchaContext: true },
    { label: "Saisissez les caractères que vous voyez dans l’image suivante" },
    { ariaLabel: "Recopiez le code de l'image" }, { placeholder: "Enter the characters shown in the picture" },
  ]) {
    assert.equal(detect.classifyDetailedField({ ...field, ...hints }), "ignore");
  }
  assert.equal(detect.classifyDetailedField({ ...field, label: "Scan the QR code image with your authenticator app" }), "totp");
  assert.equal(detect.classifyDetailedField({ ...field, label: "Code de vérification" }), "totp");
});

test("does not offer stored 2FA codes for a code sent by SMS or e-mail", () => {
  const smsText =
    "Nous venons de vous envoyer un code de validation à six chiffres par SMS. Sélectionnez \"M'appeler\" pour recevoir le code par appel vocal";
  assert.equal(detect.hasDeliveredCodeContext(smsText), true);
  assert.equal(detect.hasDeliveredCodeContext("We sent a code to your email address"), true);
  assert.equal(
    detect.hasDeliveredCodeContext("Enter the code from your authenticator app, or get a code by SMS"),
    false,
  );
  assert.equal(detect.hasDeliveredCodeContext("Saisissez le code à 6 chiffres"), false);
  const field = { type: "text", placeholder: "Saisissez le code", maxLength: 6 };
  assert.equal(detect.classifyDetailedField(field), "totp");
  assert.equal(detect.classifyDetailedField({ ...field, deliveredCodeContext: true }), "ignore");
  assert.equal(
    detect.classifyDetailedField({ type: "text", autocomplete: "one-time-code", deliveredCodeContext: true }),
    "ignore",
  );
});

test("inbox and recovery instructions are distinct from authenticator codes", () => {
  for (const prompt of [
    "Consultez vos e-mails pour trouver un code de vérification.",
    "Vérifiez votre boîte de réception pour obtenir le code.",
    "Check your email for a verification code.",
    "Check your inbox for the 6-digit code.",
    "Saisissez le code de récupération.",
    "Enter your backup code.",
  ]) assert.equal(detect.hasDeliveredCodeContext(prompt), true, prompt);
  assert.equal(detect.hasDeliveredCodeContext("Email or phone. Enter the code."), false);
  assert.equal(detect.hasDeliveredCodeContext("Code à 6 chiffres. Utiliser un code de secours"), false);
  assert.equal(detect.hasDeliveredCodeContext("6-digit code. Use a backup code instead"), false);
  assert.equal(detect.hasDeliveredCodeContext("Enter a code from your authenticator app or use a backup code."), false);
});

test("reads an authenticator code typed into a number field as a 2FA code, not a phone number", () => {
  assert.equal(detect.classifyDetailedField({ type: "tel", name: "totpPin", id: "totpPin", label: "Enter code" }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "tel", label: "Code", totpModalContext: true }), "totp");
  assert.equal(detect.classifyDetailedField({ type: "tel", label: "Numéro de téléphone" }), "tel");
  assert.equal(detect.classifyDetailedField({ type: "tel", name: "phone" }), "tel");
});

test("an identity carries the password its owner signs up with", () => {
  const named = detect.parseIdentityRecord({
    custom_fields: [
      { name: "E-mail", value: "camille@exemple.fr", kind: "email" },
      { name: "Clé de secours", value: "abc", kind: "password" },
      { name: "Mot de passe habituel", value: " Tr0ub4dor & 3 ", kind: "password" },
    ],
  });
  assert.equal(named.password, " Tr0ub4dor & 3 ");
  assert.equal(named.email, "camille@exemple.fr");

  // Another secret of the sheet is never taken for it, nor a plain text of that name.
  for (const custom_fields of [
    [{ name: "Code PIN", value: "1234", kind: "password" }],
    [{ name: "Mot de passe Wi-Fi", value: "s3cret", kind: "password" }],
    [{ name: "Mot de passe habituel", value: "visible", kind: "text" }],
    [],
  ]) {
    assert.equal(detect.parseIdentityRecord({ custom_fields }).password, "");
  }
});

test("webauthn is a modifier of the preceding autocomplete token", () => {
  const field = {type:"text", autocomplete:"username webauthn"};
  assert.equal(detect.classifyDetailedField(field), "username");
  assert.equal(detect.classifyDetailedField({...field, type:"password", autocomplete:"new-password webauthn"}), "new-password");
});

test("localhost suggestions require a matching project, including the default port", () => {
  const project = detect.localProject("http://localhost:5173/login");
  const matches = (...urls) => detect.matchesProject({urls}, project);
  assert.equal(project, "http://localhost:5173");
  assert.ok(matches("http://localhost:3000", "http://localhost:5173/admin"));
  assert.ok(matches("localhost:5173/account"));
  for (const other of ["localhost", "http://localhost:51730", "https://localhost:5173",
    "http://example.org/localhost:5173", "http://localhost:5173@example.org", "http://app.localhost:5173"]) {
    assert.equal(matches(other), false);
  }
  assert.equal(matches(), false);
  assert.equal(detect.localProject("http://localhost:80"), detect.localProject("http://localhost"));
  assert.equal(detect.localProject("https://example.org:5173"), "");
});

test("localized personal fields stay distinct from business identifiers", () => {
  for (const language of ["en", "fr", "es", "it", "de", "pt"]) {
    const presets = detect.fieldPresets(language);
    const field = (key, value) => {
      const { label: name, kind } = presets.find(preset => preset.key === key);
      return { name, kind, value };
    };
    const custom_fields = [
      field("Apple Team ID", "TEAM"), field("Company name", "Example"),
      field("First name", "Camille"), field("Last name", "Martin"),
      field("Date of birth", "2000-02-29"), field("D-U-N-S", "001234567"),
    ];
    const identity = detect.parseIdentityRecord({ custom_fields });
    assert.equal(identity.username, "");
    assert.equal(identity.organization, "Example");
    assert.equal(identity["full-name"], "Camille Martin");
    assert.equal(identity["bday-year"], "2000");
    assert.equal(custom_fields.at(-1).kind, "text");
    assert.equal(detect.parseIdentityRecord({custom_fields: [{kind:"password", name:"Nom", value:"example"}]})["family-name"], "");
  }
});

test("typed contact addresses survive translated and renamed email labels", () => {
  for (const name of ["Correo electrónico", "Bureau"]) {
    const custom_fields = [{name, value:"contact@example.org", kind:"email"}];
    assert.equal(detect.parseIdentityRecord({custom_fields}).email, "contact@example.org");
  }
});

test("one box of a split code is never a field of its own", () => {
  const box = { type: "text", autocomplete: "one-time-code", codeBox: true };
  assert.equal(detect.classifyDetailedField(box), "totp-digit");
  assert.equal(detect.classifyDetailedField({ ...box, maxLength: 6 }), "totp-digit");
  assert.equal(detect.classifyDetailedField({ ...box, deliveredCodeContext: true }), "ignore");
  assert.equal(detect.classifyDetailedField({ type: "tel", codeBox: true }), "ignore");
  assert.equal(detect.classifyDetailedField({ type: "password", codeBox: true }), "ignore");
});

test("a code received by e-mail or phone is a delivered code", () => {
  assert.equal(detect.hasDeliveredCodeContext("Entrez le code reçu sur votre adresse email d***@example.org"), true);
  assert.equal(detect.hasDeliveredCodeContext("Enter the code you received on your phone"), true);
  assert.equal(detect.hasDeliveredCodeContext("Entrez le code affiché dans votre application"), false);
  assert.equal(detect.hasDeliveredCodeContext("Code reçu dans votre application d’authentification"), false);
});
