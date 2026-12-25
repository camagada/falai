import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { noticeDisplay } from "./notices";

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

const display = noticeDisplay("ShortcutRegistrationFailed");
assert.equal(display.title, "errors.shortcutRegistrationFailedTitle");
assert.ok(
  typeof display.explanation === "function",
  "ShortcutRegistrationFailed must provide an explanation",
);

for (const [lang, expectedTitle] of [
  ["en", "Shortcut Registration Failed"],
  ["pt", "Falha ao registrar atalho"],
] as const) {
  const json = JSON.parse(
    readFileSync(
      resolve(repoRoot, `src/i18n/locales/${lang}/translation.json`),
      "utf8",
    ),
  ) as { errors?: Record<string, unknown> };
  assert.equal(json.errors?.shortcutRegistrationFailedTitle, expectedTitle);
  assert.ok(
    typeof json.errors?.shortcutRegistrationFailed === "string" &&
      json.errors.shortcutRegistrationFailed.length > 0,
  );
}

console.log("notices: all assertions passed");
