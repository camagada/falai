export function resolveEffectiveKeyboardImplementation(
  effective: string | null | undefined,
  stored: string | null | undefined,
): string {
  return effective || stored || "tauri";
}
