(() => {
  "use strict";

  const all = (selector, root = document) => Array.from(root.querySelectorAll(selector));
  const one = (selector, root = document) => root.querySelector(selector);

  const readTheme = () => {
    try { return localStorage.getItem("pecker-theme") === "light" ? "light" : "nord"; }
    catch { return "nord"; }
  };

  const applyTheme = (theme) => {
    document.documentElement.dataset.theme = theme;
    document.documentElement.style.colorScheme = theme === "light" ? "light" : "dark";
    one('meta[name="theme-color"]')?.setAttribute("content", theme === "light" ? "#f7f8fa" : "#2e3440");
    const label = one("#theme-label");
    if (label) label.textContent = theme === "light" ? "Light" : "Nord";
    one(".theme-icon-light")?.classList.toggle("hidden", theme !== "light");
    one(".theme-icon-nord")?.classList.toggle("hidden", theme === "light");
    const button = one("#theme-button");
    button?.setAttribute("aria-label", `Switch to ${theme === "light" ? "Nord" : "Light"} theme`);
  };

  applyTheme(readTheme());
  one("#theme-button")?.addEventListener("click", () => {
    const nextTheme = document.documentElement.dataset.theme === "light" ? "nord" : "light";
    try { localStorage.setItem("pecker-theme", nextTheme); } catch { /* Theme still applies for this page. */ }
    applyTheme(nextTheme);
  });

  const activateTabs = (selector, attribute, onChange) => {
    all(selector).forEach((tab) => {
      tab.addEventListener("click", () => {
        all(selector).forEach((peer) => peer.setAttribute("aria-selected", "false"));
        tab.setAttribute("aria-selected", "true");
        onChange?.(tab.dataset[attribute], tab);
      });
    });
  };

  const commitChecks = all(".commit-check");
  const scopeCount = one("#scope-count");
  const scopeCopy = one("#scope-copy");
  const toggleAll = one("#toggle-all");

  const updateCommitScope = () => {
    if (!commitChecks.length) return;
    const selected = commitChecks.filter((checkbox) => checkbox.checked).length;
    commitChecks.forEach((checkbox) => {
      checkbox.closest(".commit-row")?.classList.toggle("excluded", !checkbox.checked);
    });
    if (scopeCount) scopeCount.textContent = `${selected} / ${commitChecks.length}`;
    if (scopeCopy) {
      scopeCopy.textContent = selected === commitChecks.length
        ? `Reviewing all ${commitChecks.length} commits`
        : `Reviewing ${selected} of ${commitChecks.length} commits`;
    }
    if (toggleAll) toggleAll.textContent = selected ? "Clear" : "Select All";

    const allTab = one('[data-scope="all"]');
    const selectedTab = one('[data-scope="selected"]');
    allTab?.setAttribute("aria-selected", String(selected === commitChecks.length));
    selectedTab?.setAttribute("aria-selected", String(selected !== commitChecks.length));
  };

  commitChecks.forEach((checkbox) => checkbox.addEventListener("change", updateCommitScope));
  toggleAll?.addEventListener("click", () => {
    const shouldSelect = !commitChecks.some((checkbox) => checkbox.checked);
    commitChecks.forEach((checkbox) => { checkbox.checked = shouldSelect; });
    updateCommitScope();
  });

  activateTabs("[data-scope]", "scope", (scope) => {
    if (scope === "all") {
      commitChecks.forEach((checkbox) => { checkbox.checked = true; });
      updateCommitScope();
    }
  });

  activateTabs("[data-view]", "view", (view) => {
    const context = one(".diff-context span:nth-child(2)");
    if (context) {
      context.setAttribute("title", view === "split"
        ? "Split diff selected; this static prototype retains unified rows"
        : "Unified diff selected");
    }
  });

  activateTabs("[data-commit-display]", "commitDisplay", (display) => {
    const showingColors = display === "colors";
    one(".diff-pane")?.classList.toggle("commit-colors", showingColors);
    one("#commit-legend")?.classList.toggle("hidden", !showingColors);
    const copy = one("#attribution-copy");
    if (copy) {
      copy.textContent = showingColors
        ? "All-commit diff · changed lines use the color of the commit that last changed them"
        : "All-commit diff · standard addition and deletion highlighting";
    }
  });

  activateTabs("[data-panel]", "panel", (panel) => {
    ["comments", "general", "payload"].forEach((name) => {
      one(`#${name}-panel`)?.classList.toggle("hidden", name !== panel);
    });
  });

  activateTabs("[data-payload-view]", "payloadView", (view) => {
    one("#payload-summary")?.classList.toggle("hidden", view !== "summary");
    one("#payload-json")?.classList.toggle("hidden", view !== "json");
  });

  all(".commit-row").forEach((row) => {
    row.addEventListener("click", (event) => {
      if (event.target.closest("label")) return;
      all(".commit-row").forEach((peer) => peer.classList.remove("active"));
      row.classList.add("active");
    });
    row.addEventListener("keydown", (event) => {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        row.click();
      }
    });
  });

  all(".file-row").forEach((row) => {
    row.addEventListener("click", () => {
      all(".file-row").forEach((peer) => peer.classList.remove("active"));
      row.classList.add("active");
    });
  });

  const gitbutlerChangeIds = { "0d4a920": "cfg", "62f9d13": "bko", "a91bc2e": "rty" };
  const diffRows = all(".diff-row");
  const inlineComposerRow = one("#inline-composer-row");
  let selectionAnchor = Math.max(0, diffRows.findIndex((row) => row.classList.contains("range-start")));
  let dragAnchor = selectionAnchor;
  let dragCurrent = selectionAnchor;
  let selectingLines = false;

  const lineInfo = (row) => {
    const [oldLine, newLine] = all(".line-no", row).map((cell) => cell.textContent.trim());
    if (newLine) return { side: "new", line: Number(newLine) };
    return { side: "old", line: Number(oldLine) };
  };

  const commitColorClass = (row) => ["commit-origin-1", "commit-origin-2", "commit-origin-3"]
    .find((name) => row.classList.contains(name))
    ?.replace("origin-", "") ?? "commit-1";

  const setCommitBadge = (rows) => {
    const commitBadge = one("#composer-commit");
    const choiceField = one("#commit-choice-field");
    if (!commitBadge) return;

    const commitRows = rows.filter((row) => row.dataset.originCommit);
    const commits = [...new Set(commitRows.map((row) => row.dataset.originCommit))];
    choiceField?.classList.toggle("hidden", commits.length <= 1);

    if (commits.length === 1) {
      const sourceRow = commitRows.find((row) => row.dataset.originCommit === commits[0]);
      const swatch = document.createElement("span");
      swatch.className = `commit-swatch ${commitColorClass(sourceRow)}`;
      swatch.setAttribute("aria-hidden", "true");
      const changeId = gitbutlerChangeIds[commits[0]];
      commitBadge.replaceChildren(swatch, document.createTextNode(`origin ${changeId ? `${changeId} · ` : ""}${commits[0]}`));
      return;
    }

    commitBadge.replaceChildren(document.createTextNode(
      commits.length ? `spans ${commits.length} commits · choose target` : "unchanged context · choose target"
    ));
  };

  const showInlineComposer = (fromIndex, toIndex, focusComposer = false, placeComposer = true) => {
    const start = Math.min(fromIndex, toIndex);
    const end = Math.max(fromIndex, toIndex);
    const selectedRows = diffRows.slice(start, end + 1);
    if (!selectedRows.length || !inlineComposerRow) return;

    diffRows.forEach((row) => row.classList.remove("selected", "range-selected", "range-start", "range-end"));
    selectedRows.forEach((row) => row.classList.add("range-selected"));
    selectedRows[0].classList.add("range-start");
    selectedRows[selectedRows.length - 1].classList.add("range-end");

    const first = lineInfo(selectedRows[0]);
    const last = lineInfo(selectedRows[selectedRows.length - 1]);
    const side = selectedRows.every((row) => lineInfo(row).side === first.side) ? first.side : "mixed";
    const lineLabel = selectedRows.length === 1 ? `line ${first.line}` : `lines ${first.line}–${last.line}`;
    const location = one("#composer-location");
    if (location) location.textContent = `${side} · src/client.rs · ${lineLabel}`;

    const count = one("#selection-count");
    if (count) count.textContent = `Anchored to ${selectedRows.length} selected ${selectedRows.length === 1 ? "line" : "lines"}`;
    setCommitBadge(selectedRows);

    if (placeComposer) {
      selectedRows[selectedRows.length - 1].after(inlineComposerRow);
      inlineComposerRow.classList.remove("hidden");
      if (focusComposer) one("#observation")?.focus();
    }
  };

  diffRows.forEach((row, index) => {
    const codeCell = one(".code-cell", row);
    if (!codeCell) return;
    codeCell.tabIndex = 0;
    codeCell.setAttribute("aria-label", `Select ${lineInfo(row).side} line ${lineInfo(row).line} for a comment`);

    codeCell.addEventListener("pointerdown", (event) => {
      if (event.button !== 0) return;
      event.preventDefault();
      dragAnchor = event.shiftKey ? selectionAnchor : index;
      dragCurrent = index;
      if (!event.shiftKey) selectionAnchor = index;
      selectingLines = true;
      inlineComposerRow?.classList.add("hidden");
      document.body.classList.add("selecting-lines");
      showInlineComposer(dragAnchor, dragCurrent, false, false);
    });

    row.addEventListener("pointerenter", () => {
      if (!selectingLines) return;
      dragCurrent = index;
      showInlineComposer(dragAnchor, dragCurrent, false, false);
    });

    codeCell.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" && event.key !== " ") return;
      event.preventDefault();
      const from = event.shiftKey ? selectionAnchor : index;
      if (!event.shiftKey) selectionAnchor = index;
      showInlineComposer(from, index, true);
    });
  });

  document.addEventListener("pointerup", () => {
    if (!selectingLines) return;
    selectingLines = false;
    document.body.classList.remove("selecting-lines");
    showInlineComposer(dragAnchor, dragCurrent, true);
  });

  one("#cancel-finding")?.addEventListener("click", () => {
    inlineComposerRow?.classList.add("hidden");
    diffRows.forEach((row) => row.classList.remove("selected", "range-selected", "range-start", "range-end"));
  });

  const viewedButton = one("#viewed-button");
  viewedButton?.addEventListener("click", () => {
    const viewed = viewedButton.getAttribute("aria-pressed") !== "true";
    viewedButton.setAttribute("aria-pressed", String(viewed));
    viewedButton.classList.toggle("btn-primary", viewed);
    viewedButton.innerHTML = viewed
      ? '<svg class="icon-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="m5 12 4 4L19 6"/></svg> Viewed'
      : '<svg class="icon-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="m9 11 3 3L22 4"/><path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11"/></svg> Mark Viewed';
  });

  const findingForm = one("#finding-form");
  findingForm?.addEventListener("submit", (event) => {
    event.preventDefault();
    const observation = one("#observation");
    const request = one("#request");
    if (!observation?.value.trim()) {
      observation?.focus();
      observation?.setAttribute("aria-invalid", "true");
      return;
    }
    if (!request?.value.trim()) {
      request?.focus();
      request?.setAttribute("aria-invalid", "true");
      return;
    }
    observation.removeAttribute("aria-invalid");
    request.removeAttribute("aria-invalid");
    const button = one('button[type="submit"]', findingForm);
    if (button) {
      button.textContent = "Finding Saved";
      button.classList.add("badge-green");
    }
  });

  findingForm?.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      findingForm.requestSubmit();
    }
  });

  const payloadText = () => one("#payload-json")?.textContent.trim() ?? "{}";

  one("#copy-button")?.addEventListener("click", async (event) => {
    const button = event.currentTarget;
    try {
      await navigator.clipboard.writeText(payloadText());
      button.textContent = "Copied";
    } catch {
      button.textContent = "Copy Unavailable";
    }
  });

  one("#download-button")?.addEventListener("click", () => {
    const blob = new Blob([payloadText()], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = "review-result-v1.json";
    anchor.click();
    URL.revokeObjectURL(url);
  });

  one("#send-button")?.addEventListener("click", (event) => {
    const button = event.currentTarget;
    button.disabled = true;
    button.textContent = "Feedback Sent";
    button.classList.add("badge-green");
  });

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && inlineComposerRow && !inlineComposerRow.classList.contains("hidden")) {
      event.preventDefault();
      one("#cancel-finding")?.click();
      return;
    }

    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName ?? "");
    if (typing) return;

    if (event.key === "c") {
      event.preventDefault();
      if (inlineComposerRow?.classList.contains("hidden")) showInlineComposer(selectionAnchor, selectionAnchor);
      one("#observation")?.focus();
    }
    if (event.key === "g") {
      event.preventDefault();
      one('[data-panel="general"]')?.click();
      one("#summary")?.focus();
    }
    if (event.key === "u") {
      event.preventDefault();
      const current = one('[data-view][aria-selected="true"]');
      one(current?.dataset.view === "unified" ? '[data-view="split"]' : '[data-view="unified"]')?.click();
    }
    if (event.key === "?") {
      event.preventDefault();
      one("#help-button")?.setAttribute("title", "j/k lines · [/ ] files · c comment · g general · u diff view");
    }
  });
})();
