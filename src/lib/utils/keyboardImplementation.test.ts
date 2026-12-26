import { resolveEffectiveKeyboardImplementation } from "./keyboardImplementation";

function assert(cond: unknown, msg: string) {
  if (!cond) throw new Error(`Assertion failed: ${msg}`);
}

// During HandyKeys -> Tauri fallback, backend active implementation is "tauri"
// while stored preference remains "handy_keys".
assert(
  resolveEffectiveKeyboardImplementation("tauri", "handy_keys") === "tauri",
  "effective 'tauri' overrides stored 'handy_keys'",
);

// Before backend query resolves, falls back to stored setting.
assert(
  resolveEffectiveKeyboardImplementation(undefined, "handy_keys") ===
    "handy_keys",
  "falls back to stored 'handy_keys' when effective is unset",
);

// When both are unset, defaults to "tauri".
assert(
  resolveEffectiveKeyboardImplementation(null, undefined) === "tauri",
  "defaults to 'tauri' when both are unset",
);

console.log("keyboardImplementation: all assertions passed");
