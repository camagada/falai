import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");

const bindings = readFileSync(resolve(repoRoot, "src/bindings.ts"), "utf8");
assert.ok(
  bindings.includes('TAURI_INVOKE("restart_transcription_service")'),
  "src/bindings.ts must expose restartTranscriptionService",
);

const libRs = readFileSync(resolve(repoRoot, "src-tauri/src/lib.rs"), "utf8");
assert.ok(
  libRs.includes("commands::transcription::restart_transcription_service"),
  "src-tauri/src/lib.rs must register restart_transcription_service",
);

const footer = readFileSync(
  resolve(repoRoot, "src/components/footer/Footer.tsx"),
  "utf8",
);
const restartIndex = footer.indexOf("<RestartServiceButton />");
const updateIndex = footer.indexOf("<UpdateChecker />");
assert.ok(restartIndex !== -1, "Footer.tsx must render RestartServiceButton");
assert.ok(updateIndex !== -1, "Footer.tsx must render UpdateChecker");
assert.ok(
  restartIndex < updateIndex,
  "RestartServiceButton must appear to the left of UpdateChecker",
);

for (const [lang, expected] of [
  ["pt", "Reiniciar serviço"],
  ["en", "Restart service"],
] as const) {
  const json = JSON.parse(
    readFileSync(
      resolve(repoRoot, `src/i18n/locales/${lang}/translation.json`),
      "utf8",
    ),
  ) as { footer?: Record<string, string> };
  assert.equal(json.footer?.restartService, expected);
  assert.ok(json.footer?.restartingService);
  assert.ok(json.footer?.serviceRestarted);
}

console.log("RestartServiceButton: all assertions passed");
