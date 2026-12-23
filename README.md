<img src="native/assets/pecker.png" width="112" alt="Pecker woodpecker icon">

# Pecker

A local, keyboard-first code review tool for Git and GitButler.

AI can write and review code, but automated checks can't replace understanding what you're about to ship. Review alongside your agents to see what changed, why it changed, and whether the logic and quality meet your intent. Pecker turns your feedback into structured, actionable requests your agent can use to make the next revision.

![Sample Pecker review with two commits, four changed files, and inline comments on a route-cache diff](docs/review.png)

## Install

```sh
cargo install --path native --locked
```

Use the Rust version pinned in [`.tool-versions`](.tool-versions) or newer. On macOS, install Apple's Command Line Tools (`xcode-select --install`).

## Review changes

```sh
# Git
pecker . --base main --head HEAD --output /tmp/review.json

# GitButler
pecker . --but my-feature --output /tmp/review.json
```

Pecker compares committed changes without modifying the repository. Expand a PNG, JPEG, ICO, GIF, WebP, BMP, or TIFF diff to preview its committed versions. Press `Cmd+K` (`Ctrl+Shift+K` off macOS) to find commands and jump to files or commits. Press `?` for all shortcuts.

Pecker waits for you to submit or cancel, then writes the result. Add `--dry-run` to preview the snapshot without opening a window.

## Connect a coding agent

```sh
pecker --skills --install
```

The [agent skill](skills/pecker/SKILL.md) covers handing off feedback and continuing a review after fixes. See [DESIGN.md](DESIGN.md) for the review result and round protocols.

## License

Pecker is licensed under the [MIT License](LICENSE). Bundled third-party code and fonts retain their own licenses: [Taffy](vendor/taffy/LICENSE.md), [JetBrains Mono](native/assets/fonts/OFL-JetBrainsMono.txt), and [Inter](native/assets/fonts/OFL-Inter.txt).
