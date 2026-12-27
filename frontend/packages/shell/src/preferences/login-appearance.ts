import type { Theme } from "@rumahl/ui/themes";

/** Device-local presentation for the unauthenticated screen. No account data. */
export function rememberLoginAppearance(theme: Theme, scheme: "light" | "dark", reducedMotion = false): void {
  try {
    // Theme colour tokens are public presentation data, not credentials.
    localStorage.setItem("rumahl.login.appearance.v1", JSON.stringify({
      version: 1,
      theme: theme.id,
      scheme,
      material: theme.material === "solid" || Number(theme.tokens["material.morphism"]) <= 0 ||
        Number(theme.tokens["material.opacity"]) >= 1 ? "solid" : "translucent",
      ...(reducedMotion ? { motion: "reduced" } : {}),
      tokens: theme.tokens
    }));
  } catch {
    // Disabled storage must never prevent sign-in or theme changes.
  }
}
