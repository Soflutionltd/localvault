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
  const pending = detect.remember("item-1", 1_000);
  assert.equal(detect.readRemembered(pending, 1_000 + detect.PENDING_MS), "item-1");
  assert.equal(detect.readRemembered(pending, 1_001 + detect.PENDING_MS), null);
});
