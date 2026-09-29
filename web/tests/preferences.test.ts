import assert from "node:assert/strict"
import test from "node:test"

import { loadPreferences, savePreferences } from "../src/preferences.ts"

class MemoryStorage {
  readonly values = new Map<string, string>()

  getItem(key: string) {
    return this.values.get(key) ?? null
  }

  setItem(key: string, value: string) {
    this.values.set(key, value)
  }

  clear() {
    this.values.clear()
  }
}

const storage = new MemoryStorage()
Object.defineProperty(globalThis, "localStorage", { value: storage })

test.beforeEach(() => storage.clear())

test("line wrapping defaults to enabled", () => {
  assert.equal(loadPreferences().wrapLines, true)
})

test("line wrapping can be disabled and restored", () => {
  savePreferences({ wrapLines: false })

  assert.equal(loadPreferences().wrapLines, false)
})
