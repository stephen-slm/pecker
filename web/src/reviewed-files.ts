import { coverageKey, type CoverageFile, type ReviewCoverage } from "./review.ts"

type ReviewIdentity = { repository: { worktree: string }; vcs: { backend: string; branch_name?: string }; range: { head_ref: string } }
type ReviewedFile = { path: string; previous_path: string | null; status: string; revision_oid: string }

const storageKey = (snapshot: ReviewIdentity, file: ReviewedFile, commitOid: string | null) => `pecker-reviewed-file:v1:${JSON.stringify([snapshot.repository.worktree, snapshot.vcs.backend, snapshot.vcs.branch_name ?? snapshot.range.head_ref, commitOid, file.path])}`
const fingerprint = (file: ReviewedFile) => JSON.stringify([file.revision_oid, file.status, file.previous_path])

export function saveReviewedFile(snapshot: ReviewIdentity, file: ReviewedFile, commitOid: string | null, reviewed: boolean): string | null {
  try {
    const key = storageKey(snapshot, file, commitOid)
    if (reviewed) localStorage.setItem(key, fingerprint(file))
    else localStorage.removeItem(key)
    return null
  } catch {
    return "The file's review mark could not be saved on this device."
  }
}

export function restoreReviewedCoverage(snapshot: ReviewIdentity, files: ReviewedFile[], commitOid: string | null, coverage: ReviewCoverage): ReviewCoverage {
  const saved: CoverageFile[] = []
  try {
    for (const file of files) {
      if (localStorage.getItem(storageKey(snapshot, file, commitOid)) === fingerprint(file)) {
        saved.push({ path: file.path, revision_oid: file.revision_oid, commit_oid: commitOid })
      }
    }
  } catch {
    // An unavailable store must not prevent reviewing the current session.
  }
  const currentKeys = new Set(files.map((file) => coverageKey({ path: file.path, revision_oid: file.revision_oid, commit_oid: commitOid })))
  const merge = (entries: CoverageFile[]) => [...new Map([...entries.filter((entry) => entry.commit_oid !== commitOid || currentKeys.has(coverageKey(entry))), ...saved].map((entry) => [coverageKey(entry), entry])).values()]
  return { ...coverage, viewed_files: merge(coverage.viewed_files), reviewed_files: merge(coverage.reviewed_files) }
}
