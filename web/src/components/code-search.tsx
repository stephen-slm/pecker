import { useEffect, useRef, useState, type RefObject } from "react"
import { ArrowDown, ArrowUp, Search, X } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { collectCodeMatches } from "@/code-search"

const ALL_MATCHES = "peeker-code-matches"
const ACTIVE_MATCH = "peeker-code-active"
// Vite's CSS optimizer does not yet recognize the standard ::highlight selector.
const HIGHLIGHT_STYLES = `
  ::highlight(${ALL_MATCHES}) { color: var(--foreground); background: color-mix(in srgb, var(--accent-emphasis) 35%, var(--background)); }
  ::highlight(${ACTIVE_MATCH}) { color: var(--primary-foreground); background: var(--accent-emphasis); text-decoration: underline; }
`

export function CodeSearch({ rootRef, open, onOpenChange }: { rootRef: RefObject<HTMLDivElement | null>; open: boolean; onOpenChange: (open: boolean) => void }) {
  const [query, setQuery] = useState("")
  const [matchCase, setMatchCase] = useState(false)
  const [results, setResults] = useState<{ ranges: Range[]; truncated: boolean }>({ ranges: [], truncated: false })
  const [activeIndex, setActiveIndex] = useState(0)
  const inputRef = useRef<HTMLInputElement>(null)
  const returnFocusRef = useRef<HTMLElement | null>(null)
  const fallbackCells = useRef<Set<HTMLElement>>(new Set())
  const { ranges, truncated } = results

  function close() {
    onOpenChange(false)
    if (returnFocusRef.current?.isConnected) returnFocusRef.current.focus({ preventScroll: true })
  }
  function step(direction: number) {
    if (ranges.length) setActiveIndex((current) => (current + direction + ranges.length) % ranges.length)
  }

  useEffect(() => {
    if (!open) return
    returnFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null
    inputRef.current?.focus()
    inputRef.current?.select()
  }, [open])

  useEffect(() => {
    const keydown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && !event.altKey && event.key.toLowerCase() === "f") {
        event.preventDefault(); event.stopPropagation()
        onOpenChange(true); inputRef.current?.focus(); inputRef.current?.select()
      } else if (open && event.key === "Escape") {
        event.preventDefault(); event.stopPropagation(); close()
      } else if (open && (event.metaKey || event.ctrlKey) && !event.altKey && event.key.toLowerCase() === "g") {
        event.preventDefault(); event.stopPropagation(); step(event.shiftKey ? -1 : 1)
      }
    }
    window.addEventListener("keydown", keydown, true)
    return () => window.removeEventListener("keydown", keydown, true)
  })

  useEffect(() => {
    const root = rootRef.current
    if (!open || !root) return
    setActiveIndex(0)
    let frame = 0
    const refresh = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => {
        const next = collectCodeMatches(root, query, matchCase)
        setResults(next)
        setActiveIndex((index) => Math.max(0, Math.min(index, next.ranges.length - 1)))
      })
    }
    const containsCode = (node: Node) => node instanceof Element && (node.matches(".code-cell") || !!node.querySelector(".code-cell"))
    const observer = new MutationObserver((records) => {
      if (records.some((record) => (record.target instanceof Element ? record.target : record.target.parentElement)?.closest(".code-cell") || [...record.addedNodes, ...record.removedNodes].some(containsCode))) refresh()
    })
    observer.observe(root, { childList: true, subtree: true, characterData: true })
    refresh()
    return () => { cancelAnimationFrame(frame); observer.disconnect() }
  }, [open, query, matchCase, rootRef])

  useEffect(() => {
    const clear = () => {
      if (typeof CSS !== "undefined" && CSS.highlights) { CSS.highlights.delete(ALL_MATCHES); CSS.highlights.delete(ACTIVE_MATCH) }
      for (const cell of fallbackCells.current) { delete cell.dataset.searchMatch; delete cell.dataset.searchActive }
      fallbackCells.current.clear()
    }
    clear()
    if (!open) return
    const active = ranges[activeIndex]
    if (typeof Highlight !== "undefined" && CSS.highlights) {
      const all = new Highlight(...ranges)
      const current = new Highlight(...(active ? [active] : []))
      current.priority = 1
      CSS.highlights.set(ALL_MATCHES, all); CSS.highlights.set(ACTIVE_MATCH, current)
    } else {
      for (const range of ranges) {
        const cell = range.startContainer.parentElement?.closest<HTMLElement>(".code-cell")
        if (cell) { cell.dataset.searchMatch = "true"; fallbackCells.current.add(cell) }
      }
      const cell = active?.startContainer.parentElement?.closest<HTMLElement>(".code-cell")
      if (cell) cell.dataset.searchActive = "true"
    }
    return clear
  }, [open, ranges, activeIndex])

  useEffect(() => {
    const range = ranges[activeIndex]
    const root = rootRef.current
    if (!open || !range || !root || !root.contains(range.startContainer)) return
    const frame = requestAnimationFrame(() => {
      range.startContainer.parentElement?.scrollIntoView({ block: "center", inline: "nearest" })
      const box = range.getBoundingClientRect(), viewport = root.getBoundingClientRect()
      if (box.left < viewport.left || box.right > viewport.right) root.scrollLeft += box.left - viewport.left - 24
    })
    return () => cancelAnimationFrame(frame)
  }, [open, ranges, activeIndex, rootRef])

  if (!open) return null
  return <div className="code-search" role="search" aria-label="Code search">
    <style>{HIGHLIGHT_STYLES}</style>
    <Search className="icon-sm" aria-hidden="true" />
    <Input ref={inputRef} type="search" value={query} onChange={(event) => setQuery(event.target.value)} aria-label="Find in open code" aria-describedby="code-search-count" placeholder="Find in open code…" autoComplete="off" spellCheck={false} onKeyDown={(event) => { if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); step(event.shiftKey ? -1 : 1) } }} />
    <Button type="button" size="sm" variant={matchCase ? "secondary" : "ghost"} aria-label="Match case" aria-pressed={matchCase} onClick={() => setMatchCase((current) => !current)}>Aa</Button>
    <span id="code-search-count" className="code-search-count" role="status" aria-live="polite">{!query ? "Type to search" : ranges.length ? `${Math.min(activeIndex + 1, ranges.length)} of ${ranges.length.toLocaleString()}${truncated ? "+" : ""}` : "No matches"}</span>
    <Button type="button" size="icon" variant="ghost" disabled={!ranges.length} aria-label="Previous match" title="Previous match (Shift+Enter)" onClick={() => step(-1)}><ArrowUp className="icon-sm" /></Button>
    <Button type="button" size="icon" variant="ghost" disabled={!ranges.length} aria-label="Next match" title="Next match (Enter)" onClick={() => step(1)}><ArrowDown className="icon-sm" /></Button>
    <Button type="button" size="icon" variant="ghost" aria-label="Close code search" title="Close (Esc)" onClick={close}><X className="icon-sm" /></Button>
  </div>
}
