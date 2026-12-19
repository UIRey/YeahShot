import { invoke } from "@tauri-apps/api/core";

export type Appearance = "auto" | "light" | "dark";
const key = "yeahshot.appearance";
const system = matchMedia("(prefers-color-scheme: light)");
export function appearance(): Appearance {
  const saved = localStorage.getItem(key);
  return saved === "light" || saved === "dark" ? saved : "auto";
}
function apply() {
  const mode = appearance();
  const light = mode === "auto" ? system.matches : mode === "light";
  const root = document.documentElement;
  root.dataset.theme = light ? "light" : "dark";
  root.style.colorScheme = root.dataset.theme;
  if ("__TAURI_INTERNALS__" in window)
    void invoke("sync_appearance", { light, mode }).catch(() => {});
}
export function chooseAppearance(mode: Appearance) {
  localStorage.setItem(key, mode);
  apply();
}
window.addEventListener("storage", (e) => {
  if (e.key === key || e.key === null) apply();
});
system.addEventListener("change", () => {
  if (appearance() === "auto") apply();
});
apply();
