export type TextMatch = { start: number; end: number }
export const MAX_CODE_MATCHES = 10_000

export function findTextMatches(text: string, query: string, matchCase = false, limit = MAX_CODE_MATCHES): TextMatch[] {
  if (!query || limit <= 0) return []
  const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), matchCase ? "g" : "gi")
  const matches: TextMatch[] = []
  for (const match of text.matchAll(pattern)) {
    matches.push({ start: match.index, end: match.index + match[0].length })
    if (matches.length >= limit) break
  }
  return matches
}

export function collectCodeMatches(root: HTMLElement, query: string, matchCase: boolean): { ranges: Range[]; truncated: boolean } {
  const ranges: Range[] = []
  if (!query) return { ranges, truncated: false }
  for (const cell of root.querySelectorAll<HTMLElement>(".code-cell")) {
    if (cell.closest("[hidden], [aria-hidden='true'], .diff-row.empty, .diff-row.no_newline_marker")) continue
    const matches = findTextMatches(cell.textContent ?? "", query, matchCase, MAX_CODE_MATCHES - ranges.length + 1)
    if (!matches.length) continue
    const nodes: { node: Text; start: number; end: number }[] = []
    const walker = document.createTreeWalker(cell, NodeFilter.SHOW_TEXT)
    let offset = 0
    while (walker.nextNode()) {
      const node = walker.currentNode as Text
      nodes.push({ node, start: offset, end: offset + node.length })
      offset += node.length
    }
    for (const match of matches) {
      if (ranges.length === MAX_CODE_MATCHES) return { ranges, truncated: true }
      const first = nodes.find((node) => match.start >= node.start && match.start < node.end)
      const last = nodes.find((node) => match.end > node.start && match.end <= node.end)
      if (!first || !last) continue
      const range = document.createRange()
      range.setStart(first.node, match.start - first.start)
      range.setEnd(last.node, match.end - last.start)
      ranges.push(range)
    }
  }
  return { ranges, truncated: false }
}
