# Native UI upstream reviews

## November 25, 2026

Compared GitButler's last recorded reference, [`f8204d8162bf`](https://github.com/gitbutlerapp/gitbutler/commit/f8204d8162bfbf2f3733c0f450ed82310d52cd56) (November 18), with [`69dbd9342ad0`](https://github.com/gitbutlerapp/gitbutler/commit/69dbd9342ad04ceccb2eac57388620d2669fae3d) (November 25). Upstream is 330 commits ahead across the repository. This review focuses on native rendering, themes, navigation, and diffs.

## Adopted

- **Consistent dark soft fills.** Upstream now adjusts terminal palette hues to one OKLCH lightness before blending them into soft backgrounds. Nord's addition/removal backgrounds and their readable text have been refreshed, and Ayu uses the same derivation. Bundled constants keep this work out of the render loop. [Upstream change](https://github.com/gitbutlerapp/gitbutler/commit/0ef47c0eb8dd426046700f95d19eba9ec5b20fe8).
- **Selection colors follow the theme.** Commit selections use the active theme's foreground instead of a hardcoded Nord color. Status counts retain contrasting colors on solid selections; menus, inputs, scrollbars, links, and buttons now receive the dark palette too. [Upstream selection work](https://github.com/gitbutlerapp/gitbutler/commit/6633e97cfba0549f24630a0670d8a66010f4559d), [count contrast](https://github.com/gitbutlerapp/gitbutler/commit/8fc9d6493547df194cd421d1c9c8454cc6c9e250).
- **Compact pane headers.** File navigation and diff toolbars use the same 44px height, following upstream's smaller header spacing while preserving alignment. [Upstream change](https://github.com/gitbutlerapp/gitbutler/commit/ba7023ffb9cdcc17c32fc10c404efd97e0c8302b).

- **Word highlights across line boundaries.** Changed blocks use token alignment and multiple ranges per line, including joins, splits, Unicode, and missing final newlines. Alignment work is bounded for large unmatched blocks. [Upstream motivation](https://github.com/gitbutlerapp/gitbutler/commit/d52d6112de72dcf1933c0b84989c386459284ec4).
- **Next unreviewed file.** Space / Shift+Space navigate matching unreviewed files with wraparound and folder reveal; the file heading displays the remaining count. [Upstream navigation](https://github.com/gitbutlerapp/gitbutler/commit/bedfb207d84e0a04f9d8db1e44c830d0181b0f98).
- **Pinned comparison.** A resizable, independently scrolling pane retains an immutable file diff across main review navigation. Its header previews the file, original scope, revision, and counts; pinning another file replaces it. [Upstream pane previews](https://github.com/gitbutlerapp/gitbutler/commit/24e359faf33957a79bb898312c3b478eb5df6bf4).
- **Loading placeholders.** File rows and diff cards keep fixed skeleton shapes while scope content loads. [Upstream loading cards](https://github.com/gitbutlerapp/gitbutler/commit/02ae71d6b31f3d7f5288af420558a7b1d5b83f21).

Ayu's base palette is bundled from [Ghostty's Ayu theme](https://github.com/mbadolato/iTerm2-Color-Schemes/blob/master/ghostty/Ayu) (content blob `d4fddb9c518000ce818bea59d263141464d623f0`). It retains Ayu's gold accent. Comment text is brightened to `#a6a7a2`, and Ayu's word-highlight opacity is 10%, keeping comment contrast above 4.5:1 on context, selection, addition/removal, and word-highlight backgrounds. Syntax is parsed once and prepared for Nord, Ayu, and Light, so selecting a theme does not reload diffs or parse source again. Appearance is stored in the existing native preferences file and restored on startup; legacy `dark` maps to `nord`.

## Ayu code-review verification

Rechecked the native theme and rendered diff at `69dbd9342ad04ceccb2eac57388620d2669fae3d`. GitButler derives its semantic syntax colors from the terminal palette: green strings, cyan constants, magenta keywords, blue functions, yellow types, and red tags. Comments use its derived subtle foreground (`#6b6b6a` for this Ayu palette), rather than a separate Ayu editor theme. [Palette and syntax derivation](https://github.com/gitbutlerapp/gitbutler/blob/69dbd9342ad04ceccb2eac57388620d2669fae3d/crates/but-ui-gpui/src/theme.rs#L1010).

The native diff retains those syntax colors on both sides, uses opaque soft green/red line fills, and overlays the corresponding hue at 20% opacity for changed words in dark themes. Its comment contrast calculation covers neutral surfaces, without including those diff backgrounds. [Diff tokens](https://github.com/gitbutlerapp/gitbutler/blob/69dbd9342ad04ceccb2eac57388620d2669fae3d/crates/but-ui-gpui/src/theme.rs#L140), [line and word rendering](https://github.com/gitbutlerapp/gitbutler/blob/69dbd9342ad04ceccb2eac57388620d2669fae3d/crates/but-gpui/src/ui/diff.rs#L880).

Pecker follows that rendering model and the same base palette and semantic syntax mapping. The brighter comments and 10% Ayu word fill are deliberate readability adjustments: the upstream comment color is about 2.6:1 against changed lines and 1.6:1 against added-word highlights. Pecker checks at least 4.5:1 across context, selection, changed-line, and changed-word backgrounds. Its gold UI accent is retained from Ayu's cursor color; GitButler instead chooses a chromatic ANSI accent.

## Other useful upstream changes

- **Shared sidebar components and complete inverted row colors.** The native app increasingly uses `but-ui-gpui` components shared with its design system. Pecker uses GPUI Component, so the useful rules can be followed without importing GitButler's app-specific widgets. [Upstream migration](https://github.com/gitbutlerapp/gitbutler/commit/dd950ea368e9fac7c8a954ec47de255b5f047c09).
- **Hover visibility without layout changes.** Upstream fixed actions that changed from `display: none` only while painting, which could abort GPUI. Pecker's current controls do not use that pattern; future hover actions should reserve layout space. [Upstream fix](https://github.com/gitbutlerapp/gitbutler/commit/c27059b9cc98e7c3add1382e12948b65457ba77e).
- **Branch/worktree drawers, terminals, drag-to-stack, and merged-commit unread state** belong to GitButler's workspace management rather than Pecker's immutable review workflow.

## November 30, 2026

Compared `69dbd9342ad04ceccb2eac57388620d2669fae3d` with [`b530d78d3842b07e13d7fd1626144a78395c3163`](https://github.com/gitbutlerapp/gitbutler/commit/b530d78d3842b07e13d7fd1626144a78395c3163): 75 new commits across the repository. Native diff rendering and the Ayu palette have no substantive changes in this range.

Adopted for Pecker:

- **Persistent pane layouts and hover navigation.** Both, navigation only, code only, and navigation across the top share the same loaded review entities. A 300ms hover reveals navigation over code without resizing it. Leaving or Escape dismisses it; choosing a file from navigation-only mode restores code. Pecker includes files in the overlay because file navigation otherwise lives beside its diff. [Upstream layout control](https://github.com/gitbutlerapp/gitbutler/pull/17494).
- **Connected history rows.** Commit nodes sit on their history line, ending at the last visible commit; empty branch rows use a dash. Selected nodes retain theme contrast. [Upstream sidebar chains](https://github.com/gitbutlerapp/gitbutler/pull/17497).
- **Consistent choice menus.** Appearance, Layout, and Diff view use leading checkmarks, separate icons, and aligned shortcut columns, retaining GPUI Component’s keyboard navigation. [Upstream menus](https://github.com/gitbutlerapp/gitbutler/pull/17493).
- **Useful empty states.** Filters can be cleared in place; empty scopes can return to the combined diff or start feedback; resolved conversations can be revealed without reopening them. These actions fit immutable review rather than importing GitButler’s branch creation or application operations. [Upstream empty cards](https://github.com/gitbutlerapp/gitbutler/pull/17486).
- **Bounded activity animation.** A six-dot ring advances at 10Hz only while loading or saving, with no timer at idle. Loading placeholders remain static. Native Clippy rules prohibit continuous animation loops. [Upstream timer work](https://github.com/gitbutlerapp/gitbutler/pull/17479), [ring spinner](https://github.com/gitbutlerapp/gitbutler/pull/17499).

The next comparison should start at `b530d78d3842b07e13d7fd1626144a78395c3163`.

