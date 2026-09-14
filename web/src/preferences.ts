export type ThemePreference = "nord" | "light"
export type DiffViewPreference = "unified" | "split"

export type Preferences = {
  theme: ThemePreference
  diffView: DiffViewPreference
}

const SETTINGS_KEY = "peeker-settings"
const LEGACY_THEME_KEY = "peeker-theme"

const defaults: Preferences = {
  theme: "nord",
  diffView: "unified",
}

export function loadPreferences(): Preferences {
  try {
    const stored = localStorage.getItem(SETTINGS_KEY)
    const value = stored ? JSON.parse(stored) as Partial<Preferences> : {}
    const legacyTheme = localStorage.getItem(LEGACY_THEME_KEY)
    return {
      theme: value.theme === "light" || value.theme === "nord" ? value.theme : legacyTheme === "light" ? "light" : defaults.theme,
      diffView: value.diffView === "split" || value.diffView === "unified" ? value.diffView : defaults.diffView,
    }
  } catch {
    return defaults
  }
}

export function savePreferences(update: Partial<Preferences>) {
  try {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify({ ...loadPreferences(), ...update }))
  } catch {
    // Preferences are optional when storage is unavailable.
  }
}
