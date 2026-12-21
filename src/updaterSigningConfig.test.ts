import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");

const tauriConfig = JSON.parse(
  readFileSync(resolve(repoRoot, "src-tauri/tauri.conf.json"), "utf8"),
) as {
  plugins?: {
    updater?: {
      pubkey?: string;
    };
  };
};

const pubkey = tauriConfig.plugins?.updater?.pubkey ?? "";
assert.ok(pubkey.length > 0, "plugins.updater.pubkey must not be empty");
assert.ok(
  !pubkey.startsWith("-"),
  "plugins.updater.pubkey must be base64, not PEM/PGP armor starting with '-'",
);
assert.match(
  pubkey,
  /^[A-Za-z0-9+/=]+$/,
  "plugins.updater.pubkey must contain only valid Base64 characters",
);

const decodedPubkey = Buffer.from(pubkey, "base64").toString("utf8");
assert.ok(
  decodedPubkey.startsWith("untrusted comment:"),
  "Decoded plugins.updater.pubkey must start with 'untrusted comment:'",
);

const buildWorkflow = readFileSync(
  resolve(repoRoot, ".github/workflows/build.yml"),
  "utf8",
);

assert.ok(
  buildWorkflow.includes("if: inputs.sign-binaries"),
  "build.yml must guard signing key export with 'if: inputs.sign-binaries'",
);
assert.match(
  buildWorkflow,
  /TAURI_SIGNING_PRIVATE_KEY<<.*[\s\S]*GITHUB_ENV/,
  "build.yml must export TAURI_SIGNING_PRIVATE_KEY via heredoc to GITHUB_ENV",
);
assert.match(
  buildWorkflow,
  /TAURI_SIGNING_RPM_KEY<<.*[\s\S]*GITHUB_ENV/,
  "build.yml must export TAURI_SIGNING_RPM_KEY via heredoc to GITHUB_ENV",
);

console.log("updaterSigningConfig: all assertions passed");
