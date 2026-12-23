export type ThemePreference = "dark" | "light"
export type DiffViewPreference = "unified" | "split"

export type Preferences = {
  theme: ThemePreference
  diffView: DiffViewPreference
  persistDrafts: boolean
  wrapLines: boolean
  sidebarWidth: number
}

const SETTINGS_KEY = "pecker-settings"
const SEEN_FILES_KEY = "pecker-seen-files"
const LEGACY_THEME_KEY = "pecker-theme"

const defaults: Preferences = {
  theme: "dark",
  diffView: "unified",
  persistDrafts: false,
  wrapLines: true,
  sidebarWidth: 280,
}

export function loadPreferences(): Preferences {
  try {
    const stored = localStorage.getItem(SETTINGS_KEY)
    const value = stored ? JSON.parse(stored) as { theme?: unknown; diffView?: unknown; persistDrafts?: unknown; wrapLines?: unknown; sidebarWidth?: unknown } : {}
    const legacyTheme = localStorage.getItem(LEGACY_THEME_KEY)
    return {
      theme: value.theme === "light" ? "light" : value.theme === "dark" || value.theme === "nord" ? "dark" : legacyTheme === "light" ? "light" : defaults.theme,
      diffView: value.diffView === "split" || value.diffView === "unified" ? value.diffView : defaults.diffView,
      persistDrafts: value.persistDrafts === true,
      wrapLines: typeof value.wrapLines === "boolean" ? value.wrapLines : defaults.wrapLines,
      sidebarWidth: typeof value.sidebarWidth === "number" && value.sidebarWidth >= 220 && value.sidebarWidth <= 600 ? value.sidebarWidth : defaults.sidebarWidth,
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

export function loadSeenFiles() {
  try {
    const value = JSON.parse(localStorage.getItem(SEEN_FILES_KEY) ?? "[]")
    return new Set<string>(Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [])
  } catch {
    return new Set<string>()
  }
}

export function saveSeenFiles(files: ReadonlySet<string>) {
  try {
    localStorage.setItem(SEEN_FILES_KEY, JSON.stringify([...files]))
  } catch {
    // Seen state is optional when storage is unavailable.
  }
}
