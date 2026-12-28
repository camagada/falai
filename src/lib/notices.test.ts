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

const waylandDisplay = noticeDisplay("WaylandTauriShortcutsUnsupported");
assert.equal(
  waylandDisplay.title,
  "errors.waylandTauriShortcutsUnsupportedTitle",
);
assert.ok(
  typeof waylandDisplay.explanation === "function",
  "WaylandTauriShortcutsUnsupported must provide an explanation",
);

for (const [lang, expectedTitle] of [
  ["en", "Global Shortcuts Limited on Wayland"],
  ["pt", "Atalhos globais limitados no Wayland"],
] as const) {
  const json = JSON.parse(
    readFileSync(
      resolve(repoRoot, `src/i18n/locales/${lang}/translation.json`),
      "utf8",
    ),
  ) as { errors?: Record<string, unknown> };
  assert.equal(
    json.errors?.waylandTauriShortcutsUnsupportedTitle,
    expectedTitle,
  );
  assert.ok(
    typeof json.errors?.waylandTauriShortcutsUnsupported === "string" &&
      json.errors.waylandTauriShortcutsUnsupported.length > 0,
  );
}

const micReactivatedDisplay = noticeDisplay("MicrophoneReactivated");
assert.equal(
  micReactivatedDisplay.title,
  "errors.microphoneReactivatedTitle",
);
assert.ok(
  typeof micReactivatedDisplay.explanation === "function",
  "MicrophoneReactivated must provide an explanation",
);

for (const [lang, expectedTitle] of [
  ["en", "Microphone Reactivated"],
  ["pt", "Microfone reativado"],
] as const) {
  const json = JSON.parse(
    readFileSync(
      resolve(repoRoot, `src/i18n/locales/${lang}/translation.json`),
      "utf8",
    ),
  ) as { errors?: Record<string, unknown> };
  assert.equal(json.errors?.microphoneReactivatedTitle, expectedTitle);
  assert.ok(
    typeof json.errors?.microphoneReactivated === "string" &&
      json.errors.microphoneReactivated.length > 0,
  );
}

console.log("notices: all assertions passed");
