<img src="native/assets/pecker.png" width="112" alt="Pecker woodpecker icon">

# Pecker

A local, keyboard-first code review tool for Git and GitButler. Review commits and diffs in a native window, leave inline feedback, and send a structured JSON result back to your coding agent.

## Install

```sh
cargo install --path native --locked
```

See the [native guide](native/README.md) for build requirements and keyboard shortcuts.

## Review changes

```sh
# Git
pecker . --base main --head HEAD --output /tmp/review.json

# GitButler
pecker . --but my-feature --output /tmp/review.json
```

Pecker compares committed changes without modifying the repository. It waits for you to submit or cancel, then writes the result. Add `--dry-run` to preview the snapshot without opening a window.

## Connect a coding agent

```sh
pecker --skills --install
```

The [agent skill](skills/pecker/SKILL.md) covers handing off feedback and continuing a review after fixes. See [DESIGN.md](DESIGN.md) for the review result and round protocols.
