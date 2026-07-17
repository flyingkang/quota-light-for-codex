import assert from "node:assert/strict";
import test from "node:test";

import { createI18n, detectLocale } from "./i18n.ts";

test("detectLocale selects Chinese for Chinese language preferences", () => {
  assert.equal(detectLocale(["en-US", "zh-Hans-CN"]), "zh-CN");
});

test("detectLocale defaults to English for non-Chinese language preferences", () => {
  assert.equal(detectLocale(["fr-FR", "en-US"]), "en");
});

test("translator replaces variables", () => {
  const i18n = createI18n("en");
  assert.equal(i18n.t("meta.updatedAt", { time: "10:30 AM" }), "Updated at 10:30 AM");
});
