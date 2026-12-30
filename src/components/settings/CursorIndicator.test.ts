import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");

for (const [lang, expectedLabel] of [
  ["en", "Microphone on pointer while speaking"],
  ["pt", "Microfone no ponteiro ao falar"],
] as const) {
  const json = JSON.parse(
    readFileSync(
      resolve(repoRoot, `src/i18n/locales/${lang}/translation.json`),
      "utf8",
    ),
  ) as {
    settings?: {
      advanced?: {
        cursorIndicator?: { label?: string; description?: string };
      };
    };
  };
  const cursorIndicator = json.settings?.advanced?.cursorIndicator;
  assert.equal(cursorIndicator?.label, expectedLabel);
  assert.ok(
    typeof cursorIndicator?.description === "string" &&
      cursorIndicator.description.length > 0,
  );
}

const bindings = readFileSync(resolve(repoRoot, "src/bindings.ts"), "utf8");
assert.ok(bindings.includes("cursor_indicator_enabled?: boolean"));
assert.ok(bindings.includes("change_cursor_indicator_enabled_setting"));

console.log("CursorIndicator: all assertions passed");
