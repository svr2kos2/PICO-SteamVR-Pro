import test from "node:test";
import assert from "node:assert/strict";
import { languages, resolveLanguage, translate } from "../src/i18n.ts";
import { messages } from "../src/messages.ts";

test("manual selection, system locale and fallback", () => {
  for (const language of languages) {
    assert.equal(resolveLanguage(language, "fr"), language);
    assert.equal(resolveLanguage("", language + "-XX"), language);
  }
  assert.equal(resolveLanguage(null, "zh-Hans-CN"), "zh");
  assert.equal(resolveLanguage(null, "fr-FR"), "en");
  assert.equal(resolveLanguage("obsolete", "ja"), "en");
});

test("every translation has the same indexed arguments", () => {
  for (const [key, row] of Object.entries(messages)) {
    assert.equal(row.length, languages.length, key);
    const slots = text => (text.match(/\{\d+\}/g) ?? []).sort();
    for (const text of row) {
      assert(text.trim(), key);
      assert.deepEqual(slots(text), slots(row[0]), key);
    }
  }
  assert.equal(translate("en", "unavailable_0", "$&"), "Unavailable ($&)");
});
