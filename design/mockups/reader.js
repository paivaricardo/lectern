/*
 * SPDX-FileCopyrightText: 2026 Ricardo Paiva
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

// Lectern design mockups: the reader's behaviour.
//
// Loaded by reader.html after mockup.js, whose global `Mockup` gives the
// theme, tooltips, popovers, toasts and the shell. This file adds the
// reading settings (applied live, as custom properties on .window), the
// scrolled and paged layouts, progress and time left, fullscreen and Zen,
// find, the selection bar, the context menu and the dictionary. The URL
// parameters are listed at the top of reader.html.

(function () {
  "use strict";

  const $ = (id) => document.getElementById(id);
  const params = Mockup.params;
  const shell = $("shell");
  const pane = $("reader-pane");
  const view = $("reader-view");
  const article = $("article");
  const body = $("article-body");
  const findInput = $("find-input");

  const WORDS_PER_MINUTE = 238; // DEC-059, as in the list
  const HIGHLIGHT_COLORS = ["yellow", "green", "blue", "pink", "purple"]; // keys 1 to 5
  let lastColor = "yellow";
  const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
  const esc = (text) => String(text).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const icon = (name, cls = "icon") => `<svg class="${cls}" aria-hidden="true"><use href="#${name}"/></svg>`;

  // --- Fonts -----------------------------------------------------------------

  const TEXT_FONTS = [
    { id: "literata", name: "Literata", stack: "var(--font-literata)", note: "Made for long reading on screens" },
    { id: "source-serif", name: "Source Serif 4", stack: "var(--font-source-serif)", note: "A sturdy text serif with optical sizes" },
    { id: "newsreader", name: "Newsreader", stack: "var(--font-newsreader)", note: "An editorial serif, made for news" },
    { id: "charis", name: "Charis", stack: "var(--font-charis)", note: "A wide, robust book face" },
    { id: "atkinson", name: "Atkinson Hyperlegible Next", stack: "var(--font-atkinson)", note: "Distinct letters, made for low vision" },
    { id: "inter", name: "Inter", stack: "var(--font-inter)", note: "A neutral sans made for screens" },
    { id: "system", name: "System Font", stack: "var(--document-font-family)", note: "Adwaita Sans, from your settings" },
  ];
  // A family chosen earlier with "Choose an Installed Font…" (GtkFontDialog).
  const CUSTOM_FONTS = [
    { id: "noto-serif", name: "Noto Serif", stack: '"Noto Serif", serif', note: "From your system", custom: true },
  ];
  const SAME_AS_TEXT = { id: "same", name: "Same as Text", stack: "var(--reader-font-family)", note: "Follows the text font" };
  const CODE_FONTS = [
    { id: "system", name: "System Monospace", stack: "var(--monospace-font-family)", note: "Adwaita Mono, from your settings" },
  ];

  const allTextFonts = () => [...TEXT_FONTS, ...CUSTOM_FONTS];
  const textFont = (id) => allTextFonts().find((f) => f.id === id) || TEXT_FONTS[0];

  // --- Settings ----------------------------------------------------------------

  const DEFAULTS = {
    bg: "system", size: 100, font: "literata", layout: "scrolled",
    lineHeight: 1.6, paragraph: 1, wordSpacing: 0, letterSpacing: 0, width: 65, margins: 24,
    justify: false, hyphenate: true, headingFont: "same", codeFont: "system",
  };
  const LAYOUT_KEYS = ["lineHeight", "paragraph", "wordSpacing", "letterSpacing", "width", "margins", "justify", "hyphenate"];
  const SIZES = [70, 80, 90, 100, 110, 120, 135, 150, 175, 200];
  const signed = (v) => (v === 0 ? "Normal" : v > 0 ? `+${v}%` : `−${-v}%`);
  const decimal = (v) => (Number.isInteger(v) ? v.toFixed(1) : String(+v.toFixed(2)));
  const SPINS = [
    { key: "lineHeight", label: "Line Height", min: 1.2, max: 2.2, step: 0.1, format: (v) => v.toFixed(1) },
    { key: "paragraph", label: "Paragraph Spacing", min: 0, max: 2, step: 0.25, format: (v) => (v === 0 ? "Indent" : decimal(v)) },
    { key: "wordSpacing", label: "Word Spacing", min: -10, max: 50, step: 5, format: signed },
    { key: "letterSpacing", label: "Letter Spacing", min: -2, max: 10, step: 1, format: signed },
    { key: "width", label: "Column Width", min: 45, max: 90, step: 5, format: (v) => `${v} characters` },
    { key: "margins", label: "Margins", min: 12, max: 72, step: 12, format: (v) => `${v} px` },
  ];

  const s = { ...DEFAULTS };
  let charWidth = 8.4; // px per character of the text face, measured
  let readingTime = 4; // minutes for the whole article, not rounded
  let minutes = 4; // the same, rounded

  // --- Applying the settings -------------------------------------------------

  function apply() {
    const set = (name, value) => shell.style.setProperty(name, value);
    set("--reader-font-family", textFont(s.font).stack);
    set("--reader-heading-font-family", s.headingFont === "same" ? "var(--reader-font-family)" : textFont(s.headingFont).stack);
    set("--reader-code-font-family", (CODE_FONTS.find((f) => f.id === s.codeFont) || CODE_FONTS[0]).stack);
    set("--reader-font-size", `${(18 * s.size) / 100}px`);
    set("--reader-line-height", String(s.lineHeight));
    set("--reader-paragraph-spacing", String(s.paragraph));
    // Word spacing is a share of the space (about a quarter of an em);
    // letter spacing a share of the em.
    set("--reader-word-spacing", `${((s.wordSpacing / 100) * 0.25).toFixed(4)}em`);
    set("--reader-letter-spacing", `${(s.letterSpacing / 100).toFixed(3)}em`);
    set("--reader-margin", `${s.margins}px`);
    set("--reader-text-align", s.justify ? "justify" : "start");
    set("--reader-hyphens", s.hyphenate ? "auto" : "manual");
    // In WebKit, pretty cancels the hyphenation and, justified, opens gaps.
    set("--reader-wrap", s.justify || s.hyphenate ? "wrap" : "pretty");
    shell.classList.toggle("indent", s.paragraph === 0);
    pane.dataset.bg = s.bg;
    pane.classList.toggle("paged", s.layout !== "scrolled");
    measure();
    syncControls();
    relayout();
  }

  // The column width is a number of characters: measure the text face's
  // average character width on a line of the article's language, with the
  // size and spacing settings applied, and multiply.
  const PROBE_TEXT = "Every reading room I have loved had one piece of furniture in common: not the chair, nor the lamp, but the stand.";
  let probe = null;
  function measure() {
    if (!probe) {
      const box = document.createElement("div");
      box.className = "measure-probe";
      box.setAttribute("aria-hidden", "true");
      probe = document.createElement("span");
      probe.textContent = article.lang === "en" ? PROBE_TEXT : body.querySelector("p").textContent.trim().slice(0, 110);
      box.append(probe);
      article.append(box);
    }
    charWidth = probe.getBoundingClientRect().width / probe.textContent.length || charWidth;
    shell.style.setProperty("--reader-measure", `${Math.round(charWidth * s.width)}px`);
  }

  // --- Scrolled and paged layouts ----------------------------------------------

  let pageIndex = 0;
  let pageCount = 1;
  let pageStep = 1;

  function zen() { return shell.classList.contains("zen"); }
  function fullscreen() { return shell.classList.contains("fullscreen"); }

  // A right-to-left article turns its pages the other way: the next page is
  // at the left, for the arrows, the buttons and a sideways scroll.
  function rtl() { return article.dir === "rtl"; }

  // How far an element starts from the article's first line edge.
  function inlineStart(element) {
    const box = article.getBoundingClientRect();
    const rect = element.getBoundingClientRect();
    return rtl() ? box.right - rect.right : rect.left - box.left;
  }

  // The place: the top edge of the view, as a share of the article. It is
  // what a new layout keeps, and what syncs with Instapaper.
  function place() {
    if (s.layout === "scrolled") {
      const max = view.scrollHeight - view.clientHeight;
      return max > 0 ? clamp(view.scrollTop / max, 0, 1) : 0;
    }
    return keptPlace ?? (pageCount > 1 ? pageIndex / (pageCount - 1) : 0);
  }

  // Pages round the place; a new layout starts from the exact one, so that
  // going back to the old layout, or window size, goes back to the same text.
  let keptPlace = null;

  // Lay the article out again, keeping the reading position (as a share of
  // the text, since the column reflows).
  function relayout(keep = place()) {
    const props = ["--page-width", "--page-columns", "--page-gap", "--page-offset", "--page-height", "--page-top", "--page-bottom"];
    if (s.layout === "scrolled") {
      props.forEach((p) => pane.style.removeProperty(p));
      const max = view.scrollHeight - view.clientHeight;
      view.scrollTop = keep * max;
      updateProgress();
      return;
    }
    const width = view.clientWidth;
    const height = view.clientHeight;
    const narrow = Mockup.media.narrow.matches;
    // Wide panes keep room for the page-turn buttons in the margins.
    const side = narrow ? s.margins : Math.max(s.margins, 68);
    const gap = Math.max(2 * s.margins, 56);
    const measurePx = Math.round(charWidth * s.width);
    let columns = 1;
    let column = Math.floor(Math.min(measurePx, width - 2 * side));
    if (s.layout === "two") {
      const two = Math.floor(Math.min(measurePx, (width - 2 * side - gap) / 2));
      // Two columns only when each still holds 50 characters.
      if (two >= charWidth * 50) { columns = 2; column = two; }
    }
    const pageWidth = columns * column + (columns - 1) * gap;
    // In fullscreen the bars lie over the page; with find open they stay.
    const top = zen() ? 56 : !fullscreen() ? 32 : pane.classList.contains("find-open") ? 112 : 60;
    pane.style.setProperty("--page-width", `${pageWidth}px`);
    pane.style.setProperty("--page-columns", String(columns));
    pane.style.setProperty("--page-gap", `${gap}px`);
    pane.style.setProperty("--page-height", `${height}px`);
    pane.style.setProperty("--page-top", `${top}px`);
    pane.style.setProperty("--page-bottom", `${zen() ? 56 : 44}px`);
    pageStep = pageWidth + gap;
    pageCount = Math.max(1, Math.floor((inlineStart($("article-end")) + 1) / pageStep) + 1);
    setPage(Math.round(keep * (pageCount - 1)), false);
    keptPlace = keep;
  }

  function setPage(index, animate = true) {
    pageIndex = clamp(index, 0, pageCount - 1);
    keptPlace = null;
    if (!animate) article.style.transition = "none";
    pane.style.setProperty("--page-offset", `${(rtl() ? 1 : -1) * pageIndex * pageStep}px`);
    if (!animate) {
      void article.offsetWidth;
      article.style.transition = "";
    }
    // The buttons are named by what they do; their sides never change.
    [[$("page-prev"), rtl(), "Left"], [$("page-next"), !rtl(), "Right"]].forEach(([button, forward, key]) => {
      button.disabled = forward ? pageIndex >= pageCount - 1 : pageIndex === 0;
      button.title = `${forward ? "Next" : "Previous"} Page (${key})`;
      button.setAttribute("aria-label", forward ? "Next Page" : "Previous Page");
    });
    closeTextPopovers();
    updateProgress();
  }

  function turn(step) {
    closeTextPopovers(); // what they point at may be gone
    if (s.layout !== "scrolled") setPage(pageIndex + step);
  }

  // The page that shows an element, in paged mode.
  function pageOf(element) {
    return clamp(Math.floor((inlineStart(element) + 1) / pageStep), 0, pageCount - 1);
  }

  // Bring an element into view: scroll it to a share of the height, or turn
  // to its page.
  function reveal(element, at = 0.4) {
    if (s.layout === "scrolled") {
      const rect = element.getBoundingClientRect();
      const box = view.getBoundingClientRect();
      view.scrollTop += rect.top - box.top - box.height * at;
    } else {
      setPage(pageOf(element), false);
    }
  }

  // --- Progress and time left ------------------------------------------------

  // The progress: the share of the article above the last visible line. It
  // is 0 until the reader moves, and it stops at 99% until the article is
  // finished: its end in view for five seconds, or Space (or the key of the
  // next page) pressed there. Going back lowers it again.
  let finished = false;
  let finishTimer = 0;

  function atEnd() {
    if (s.layout !== "scrolled") return pageIndex >= pageCount - 1;
    return $("article-end").getBoundingClientRect().bottom <= view.getBoundingClientRect().bottom + 1;
  }

  function progress() {
    if (finished) return 1;
    if (s.layout !== "scrolled") return pageIndex === 0 ? 0 : Math.min((pageIndex + 1) / pageCount, 0.99);
    if (view.scrollTop < 2) return 0;
    const top = article.getBoundingClientRect().top;
    const end = $("article-end").getBoundingClientRect().bottom;
    return clamp((view.getBoundingClientRect().bottom - top) / (end - top), 0, 0.99);
  }

  function finish() {
    finished = true;
    updateProgress();
  }

  function updateProgress() {
    if (!atEnd()) finished = false;
    if (!atEnd() || finished) {
      window.clearTimeout(finishTimer);
      finishTimer = 0;
    } else if (!finishTimer) {
      finishTimer = window.setTimeout(finish, 5000);
    }
    const f = progress();
    $("progress-fill").style.width = `${(f * 100).toFixed(1)}%`;
    $("progress").setAttribute("aria-valuenow", String(Math.round(f * 100)));
    $("edge-progress").style.setProperty("--value", String(f));
    const left = `${Math.max(1, Math.round(readingTime * (1 - f)))} min left`;
    const paged = s.layout !== "scrolled" ? `Page ${pageIndex + 1} of ${pageCount}` : "";
    $("reader-subtitle").textContent = paged || (finished ? "Finished" : f === 0 ? `${minutes} min read` : left);
    $("reader-status").textContent = paged || (finished ? "Finished" : left);
    updateRow(f);
  }

  let scrollFrame = 0;
  view.addEventListener("scroll", () => {
    if (scrollFrame) return;
    scrollFrame = requestAnimationFrame(() => {
      scrollFrame = 0;
      followAnchor();
      if (s.layout === "scrolled") updateProgress();
    });
  });

  // The scroll wheel turns pages in paged mode, one notch at a time.
  let wheelLock = 0;
  view.addEventListener("wheel", (event) => {
    if (s.layout === "scrolled") return;
    const box = event.target.closest(".table-scroll"); // a table scrolls in its own box first
    if (box && (event.deltaY > 0 ? box.scrollTop + box.clientHeight < box.scrollHeight - 1 : event.deltaY < 0 && box.scrollTop > 0)) return;
    if (box && event.deltaX && box.scrollWidth > box.clientWidth) return;
    event.preventDefault();
    if (Date.now() < wheelLock || Math.abs(event.deltaY) + Math.abs(event.deltaX) < 4) return;
    wheelLock = Date.now() + 350;
    turn(event.deltaY + (rtl() ? -event.deltaX : event.deltaX) > 0 ? 1 : -1);
  }, { passive: false });

  new ResizeObserver(() => {
    measure();
    relayout();
  }).observe(view);

  // --- Settings popover ----------------------------------------------------------

  const PAGE_DEPTH = { main: 0, font: 1, layout: 1, advanced: 1, heading: 2, code: 2 };
  const PAGE_PARENT = { font: "main", layout: "main", advanced: "main", heading: "advanced", code: "advanced" };
  let currentPage = "main";

  function showPage(name) {
    const back = PAGE_DEPTH[name] < PAGE_DEPTH[currentPage];
    currentPage = name;
    document.querySelectorAll(".popover-page").forEach((page) => {
      const on = page.dataset.page === name;
      page.classList.toggle("active", on);
      page.classList.toggle("from-back", on && back);
    });
    // Each page has its own height.
    const button = document.querySelector("[data-popover='reading-popover'][aria-expanded='true']");
    if (button) Mockup.fitPopover($("reading-popover"), button);
  }

  function fontRow(font, checked) {
    const remove = font.custom
      ? `<button class="button image flat small" data-remove-font="${font.id}" title="Remove ${esc(font.name)}" aria-label="Remove ${esc(font.name)}">${icon("i-user-trash")}</button>`
      : "";
    return `<div class="font-row" role="radio" tabindex="${checked ? 0 : -1}" aria-checked="${checked}" data-font="${font.id}">
      <span class="font-name" style="font-family: ${esc(font.stack)}">${esc(font.name)}</span>
      <span class="font-note">${esc(font.note)}</span>
      <span class="end">${remove}${icon("i-object-select", "icon check")}</span>
    </div>`;
  }

  function renderFontLists() {
    $("font-list").innerHTML = TEXT_FONTS.map((f) => fontRow(f, s.font === f.id)).join("")
      + (CUSTOM_FONTS.length ? `<div class="settings-caption">Custom</div>${CUSTOM_FONTS.map((f) => fontRow(f, s.font === f.id)).join("")}` : "");
    $("heading-list").innerHTML = [SAME_AS_TEXT, ...allTextFonts()].map((f) => fontRow(f, s.headingFont === f.id)).join("");
    $("code-list").innerHTML = CODE_FONTS.map((f) => fontRow(f, s.codeFont === f.id)).join("");
  }

  function renderSpinRows() {
    $("spin-rows").innerHTML = SPINS.map((spin) => `<div class="spin-row">
      <span class="label" id="spin-${spin.key}">${spin.label}</span>
      <span class="value" id="value-${spin.key}"></span>
      <button class="button" data-spin="${spin.key}" data-dir="-1" title="Decrease ${spin.label}" aria-label="Decrease ${spin.label}">${icon("i-value-decrease")}</button>
      <button class="button" data-spin="${spin.key}" data-dir="1" title="Increase ${spin.label}" aria-label="Increase ${spin.label}">${icon("i-value-increase")}</button>
    </div>`).join("");
  }

  function syncControls() {
    document.querySelectorAll(".bg-swatches [data-bg]").forEach((b) => b.setAttribute("aria-checked", String(b.dataset.bg === s.bg)));
    document.querySelectorAll("[data-layout]").forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.layout === s.layout)));
    $("size-label").textContent = `${s.size}%`;
    const font = textFont(s.font);
    $("font-value").textContent = font.name;
    $("font-value").style.fontFamily = font.stack;
    $("heading-value").textContent = s.headingFont === "same" ? SAME_AS_TEXT.name : textFont(s.headingFont).name;
    $("code-value").textContent = (CODE_FONTS.find((f) => f.id === s.codeFont) || CODE_FONTS[0]).name;
    SPINS.forEach((spin) => {
      $(`value-${spin.key}`).textContent = spin.format(s[spin.key]);
      document.querySelector(`[data-spin="${spin.key}"][data-dir="-1"]`).disabled = s[spin.key] <= spin.min + 1e-9;
      document.querySelector(`[data-spin="${spin.key}"][data-dir="1"]`).disabled = s[spin.key] >= spin.max - 1e-9;
    });
    document.querySelectorAll("[data-switch]").forEach((b) => b.setAttribute("aria-checked", String(!!s[b.dataset.switch])));
    renderFontLists();
  }

  function stepSize(direction) {
    if (direction === 0) {
      s.size = 100;
    } else {
      const index = SIZES.indexOf(s.size);
      s.size = SIZES[clamp((index < 0 ? 3 : index) + direction, 0, SIZES.length - 1)];
    }
    apply();
  }

  // --- Fullscreen and Zen ----------------------------------------------------------

  function setFullscreen(on, fromUser = false) {
    shell.classList.toggle("fullscreen", on);
    pane.classList.remove("bars-revealed");
    if (fromUser && document.fullscreenEnabled) {
      if (on && !document.fullscreenElement) document.documentElement.requestFullscreen().catch(() => {});
      if (!on && document.fullscreenElement) document.exitFullscreen().catch(() => {});
    }
    relayout();
  }

  let zenToastShown = false;
  function setZen(on, fromUser = false) {
    shell.classList.toggle("zen", on);
    shell.classList.remove("pointer-idle", "leave-shown");
    if (on && fromUser && !zenToastShown) {
      zenToastShown = true;
      Mockup.toast("Press Esc to leave Zen mode");
    }
    relayout();
  }

  // What Esc does, one thing at a time, from the top: a page of the reading
  // settings, a popover, the sections over the list (medium windows), the
  // find bar, Zen, then fullscreen. The focus goes back to the page.
  function escape() {
    const popover = document.querySelector(".popover.open");
    if (popover) {
      if (popover.id === "reading-popover" && PAGE_PARENT[currentPage]) return showPage(PAGE_PARENT[currentPage]);
      Mockup.closePopovers();
      closeTextPopovers();
      return focusPage();
    }
    const overlay = Mockup.media.medium.matches && !Mockup.media.narrow.matches && !zen() && !fullscreen();
    if (overlay && Mockup.shell.sidebarVisible()) return Mockup.shell.setSidebar(false);
    if ($("find-bar").classList.contains("open")) { setFindOpen(false); return focusPage(); }
    if (zen()) return setZen(false);
    if (fullscreen()) return setFullscreen(false, true);
    return undefined;
  }

  function focusPage() { view.focus({ preventScroll: true }); }

  // The browser keeps Esc for itself while the page is fullscreen: it only
  // leaves its own fullscreen. Do here what Esc would have done; with more
  // to close first, the fullscreen layout stays and fills the window.
  document.addEventListener("fullscreenchange", () => {
    if (!document.fullscreenElement && fullscreen()) escape();
  });

  // The top bars come back when the pointer touches the top edge, and leave
  // when it moves down into the page, unless a popover is open or the find
  // entry has focus.
  function revealBars(on) {
    if (!fullscreen()) return;
    pane.classList.toggle("bars-revealed", on);
  }
  $("reveal-zone").addEventListener("pointerenter", () => revealBars(true));
  pane.addEventListener("pointermove", (event) => {
    if (!fullscreen() || !pane.classList.contains("bars-revealed")) return;
    if (document.querySelector(".popover.open") || document.activeElement === findInput) return;
    const bars = [...pane.querySelectorAll(":scope > .top-bar")].filter((b) => b.offsetParent !== null);
    const bottom = Math.max(...bars.map((b) => b.getBoundingClientRect().bottom));
    if (event.clientY > bottom + 24) revealBars(false);
  });
  pane.addEventListener("focusin", (event) => {
    if (event.target.closest(".top-bar")) revealBars(true);
  });

  // Without a keyboard: a tap on the text brings fullscreen's bars back, or
  // sends them away; in Zen mode it offers the way out, as the pointer does
  // at the bottom edge.
  let leaveTimer = 0;
  function offerLeaveZen() {
    shell.classList.add("leave-shown");
    window.clearTimeout(leaveTimer);
    leaveTimer = window.setTimeout(() => shell.classList.remove("leave-shown"), 4000);
  }
  view.addEventListener("pointerup", (event) => {
    if (event.pointerType !== "touch" || event.target.closest("a, mark.highlight") || !window.getSelection().isCollapsed) return;
    if (zen()) offerLeaveZen();
    else if (fullscreen()) revealBars(!pane.classList.contains("bars-revealed"));
  });

  let idleTimer = 0;
  document.addEventListener("pointermove", (event) => {
    if (!zen()) return;
    if (event.pointerType === "mouse" && event.clientY > window.innerHeight - 48) offerLeaveZen();
    shell.classList.remove("pointer-idle");
    window.clearTimeout(idleTimer);
    idleTimer = window.setTimeout(() => shell.classList.add("pointer-idle"), 2000);
  });

  // --- Find ------------------------------------------------------------------------

  let matches = [];
  let current = -1;

  function setFindOpen(open) {
    $("find-bar").classList.toggle("open", open);
    pane.classList.toggle("find-open", open);
    document.querySelectorAll("[data-command='find']").forEach((b) => b.setAttribute("aria-pressed", String(open)));
    if (open) {
      revealBars(true);
      findInput.focus();
      findInput.select();
    } else {
      clearMatches();
      findInput.value = "";
      $("find-count").textContent = "";
      if (fullscreen()) revealBars(false);
    }
    relayout();
  }

  function unwrap(selector) {
    article.querySelectorAll(selector).forEach((mark) => {
      const parent = mark.parentNode;
      mark.replaceWith(...mark.childNodes);
      parent.normalize();
    });
  }

  function clearMatches() {
    unwrap("mark.find-match");
    matches = [];
    current = -1;
  }

  // Text nodes of the article that a reader can see and search.
  function textNodes(root = article) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
      acceptNode(node) {
        if (!node.nodeValue.trim()) return NodeFilter.FILTER_REJECT;
        if (node.parentElement.closest(".measure-probe, svg, .reader-source")) return NodeFilter.FILTER_REJECT;
        return NodeFilter.FILTER_ACCEPT;
      },
    });
    const nodes = [];
    while (walker.nextNode()) nodes.push(walker.currentNode);
    return nodes;
  }

  // Without case and accents, one letter for one letter, so that the offsets
  // still hold in the text.
  function fold(text) {
    return Array.from({ length: text.length }, (_, i) => text[i].toLowerCase().normalize("NFD")[0]).join("");
  }

  function find(query, index = 0) {
    clearMatches();
    if (query) {
      const needle = fold(query);
      textNodes().forEach((node) => {
        const text = node.nodeValue;
        const lower = fold(text);
        const spots = [];
        for (let at = lower.indexOf(needle); at >= 0; at = lower.indexOf(needle, at + needle.length)) spots.push(at);
        for (let i = spots.length - 1; i >= 0; i -= 1) {
          const match = node.splitText(spots[i]);
          match.splitText(needle.length);
          const mark = document.createElement("mark");
          mark.className = "find-match";
          match.replaceWith(mark);
          mark.append(match);
        }
      });
      matches = [...article.querySelectorAll("mark.find-match")];
      current = matches.length ? clamp(index, 0, matches.length - 1) : -1;
    }
    showMatch();
  }

  function showMatch() {
    matches.forEach((m, i) => m.classList.toggle("current", i === current));
    const count = $("find-count");
    if (!findInput.value) count.textContent = "";
    else count.textContent = matches.length ? `${current + 1} of ${matches.length}` : "No results";
    if (current >= 0) reveal(matches[current], 0.35);
  }

  function nextMatch(step) {
    if (!matches.length) return;
    current = (current + step + matches.length) % matches.length;
    showMatch();
  }

  findInput.addEventListener("input", () => find(findInput.value));
  findInput.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      nextMatch(event.shiftKey ? -1 : 1);
    }
  });
  $("find-prev").addEventListener("click", () => nextMatch(-1));
  $("find-next").addEventListener("click", () => nextMatch(1));

  // --- Selection bar, context menu and dictionary ------------------------------------

  let selectedRange = null;
  let selectedText = "";

  function closeTextPopovers() {
    ["selection-bar", "dictionary", "context-menu", "footnote"].forEach((id) => $(id).classList.remove("open"));
  }

  // The selection bar and the dictionary point at the text and follow it
  // while it scrolls, as a GtkPopover with pointing-to does; they close
  // when the text leaves the view. The context menu is modal, as a
  // GtkPopoverMenu is: the wheel closes it, as a click outside does.
  let anchored = null;
  view.addEventListener("wheel", () => $("context-menu").classList.remove("open"), { passive: true });

  function followAnchor() {
    if (!anchored || !anchored.popover.classList.contains("open")) return;
    const rect = anchorRect(anchored.range);
    const box = view.getBoundingClientRect();
    if (rect.bottom < box.top || rect.top > box.bottom) {
      anchored.popover.classList.remove("open");
      return;
    }
    positionAt(anchored.popover, rect, anchored.prefer);
  }

  // Place a popover at a rectangle of the page: above it if it fits, else
  // below, centered on it and kept inside the window.
  function positionAt(popover, rect, prefer = "above") {
    const area = shell.getBoundingClientRect();
    const width = popover.offsetWidth;
    const height = popover.offsetHeight;
    const center = rect.left + rect.width / 2 - area.left;
    // It stays inside the reader, off the list, while the reader is wider.
    const page = pane.getBoundingClientRect();
    const from = page.width >= width + 12 ? page.left - area.left : 0;
    const left = clamp(center - width / 2, from + 6, area.width - width - 6);
    const roomAbove = rect.top - area.top - 10 - height >= 6;
    const roomBelow = rect.bottom - area.top + 10 + height <= area.height - 6;
    const above = prefer === "above" ? roomAbove || !roomBelow : !roomBelow && roomAbove;
    const top = above ? rect.top - area.top - height - 10 : rect.bottom - area.top + 10;
    popover.classList.toggle("above", above);
    popover.style.left = `${Math.round(left)}px`;
    popover.style.top = `${Math.round(top)}px`;
    popover.style.setProperty("--arrow-x", `${Math.round(clamp(center - left, 18, width - 18))}px`);
  }

  function openAt(popover, range, prefer = "above") {
    Mockup.closePopovers();
    popover.classList.add("open");
    anchored = { popover, range: range.cloneRange(), prefer };
    positionAt(popover, anchorRect(range), prefer);
  }

  // The rectangle to point at: the selection's first line, as wide as the
  // selection's box, so a long selection gets the bar over its start.
  function anchorRect(range) {
    const rects = [...range.getClientRects()].filter((r) => r.width > 1);
    const first = rects[0] || range.getBoundingClientRect();
    const box = range.getBoundingClientRect();
    return rects.length > 1 ? new DOMRect(box.left, first.top, box.width, first.height) : first;
  }

  function showSelectionBar(range) {
    selectedRange = range.cloneRange();
    selectedText = range.toString().replace(/\s+/g, " ").trim();
    if (!selectedText) return;
    openAt($("selection-bar"), range);
  }

  // A click in the text drops a selection made from the URL.
  article.addEventListener("mousedown", () => unwrap(".mock-selection"));

  document.addEventListener("mouseup", (event) => {
    if (event.button !== 0 || !event.target.closest("#reader-view")) return;
    window.setTimeout(() => {
      const selection = window.getSelection();
      if (!selection.rangeCount || selection.isCollapsed) return;
      const range = selection.getRangeAt(0);
      if (!article.contains(range.commonAncestorContainer)) return;
      showSelectionBar(range);
    }, 0);
  });

  // The word under the pointer, for a context menu with no selection.
  function wordAt(x, y) {
    let node = null;
    let offset = 0;
    if (document.caretPositionFromPoint) {
      const pos = document.caretPositionFromPoint(x, y);
      if (pos) { node = pos.offsetNode; offset = pos.offset; }
    } else if (document.caretRangeFromPoint) {
      const r = document.caretRangeFromPoint(x, y);
      if (r) { node = r.startContainer; offset = r.startOffset; }
    }
    if (!node || node.nodeType !== Node.TEXT_NODE || !article.contains(node)) return null;
    const text = node.nodeValue;
    let start = offset;
    let end = offset;
    while (start > 0 && /[\p{L}\p{N}'’-]/u.test(text[start - 1])) start -= 1;
    while (end < text.length && /[\p{L}\p{N}'’-]/u.test(text[end])) end += 1;
    if (start === end) return null;
    const range = document.createRange();
    range.setStart(node, start);
    range.setEnd(node, end);
    return range;
  }

  function shortTerm(text) {
    return text.length > 24 ? `${text.slice(0, 23).trim()}…` : text;
  }

  function openContextMenu(x, y, range) {
    selectedRange = range.cloneRange();
    selectedText = range.toString().replace(/\s+/g, " ").trim();
    const menu = $("context-menu");
    menu.querySelectorAll("[data-term-label]").forEach((label) => {
      label.textContent = label.dataset.termLabel.replace("%s", shortTerm(selectedText));
    });
    Mockup.openMenuAt(menu, x, y);
  }

  article.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    const selection = window.getSelection();
    let range = selection.rangeCount && !selection.isCollapsed ? selection.getRangeAt(0) : null;
    if (!range || !article.contains(range.commonAncestorContainer)) {
      range = wordAt(event.clientX, event.clientY);
      if (!range) return;
      selection.removeAllRanges();
      selection.addRange(range);
    }
    openContextMenu(event.clientX, event.clientY, range);
  });

  // A footnote's mark shows the note in a popover; the arrow after a note
  // goes back to its mark. Any other link opens in the browser.
  article.addEventListener("click", (event) => {
    const link = event.target.closest("a");
    if (!link) return;
    event.preventDefault();
    const target = document.getElementById((link.getAttribute("href") || "").slice(1));
    if (link.matches("[data-footnote-ref]") && target) {
      const note = target.cloneNode(true);
      note.querySelectorAll("[data-footnote-backref]").forEach((a) => a.remove());
      $("footnote-text").innerHTML = note.innerHTML;
      $("footnote").dir = article.dir;
      const range = document.createRange();
      range.selectNodeContents(link);
      openAt($("footnote"), range);
      event.stopPropagation(); // mockup.js closes popovers on a click outside them
    } else if (link.matches("[data-footnote-backref]") && target) {
      reveal(target);
    } else {
      Mockup.toast("Opens the link in the browser");
    }
  });

  // Wrap a range's text in marks, one per text node it touches.
  function wrapRange(range, className) {
    const marks = [];
    textNodes(range.commonAncestorContainer.nodeType === Node.TEXT_NODE ? range.commonAncestorContainer.parentNode : range.commonAncestorContainer)
      .filter((node) => range.intersectsNode(node))
      .forEach((node) => {
        let target = node;
        const start = node === range.startContainer ? range.startOffset : 0;
        const end = node === range.endContainer ? range.endOffset : node.nodeValue.length;
        if (end <= start) return;
        if (end < target.nodeValue.length) target.splitText(end);
        if (start > 0) target = target.splitText(start);
        const mark = document.createElement("mark");
        mark.className = className;
        target.replaceWith(mark);
        mark.append(target);
        marks.push(mark);
      });
    return marks;
  }

  function lookUp(tab, range = selectedRange) {
    if (!range) return;
    const word = (range.toString() || "").trim();
    const known = /^lecterns?$/i.test(word);
    const popover = $("dictionary");
    popover.querySelectorAll("[data-dict-page]").forEach((page) => {
      if (!page.dataset.original) page.dataset.original = page.innerHTML;
      page.innerHTML = known ? page.dataset.original : notFound(page.dataset.dictPage, word);
    });
    setDictTab(tab);
    openAt(popover, range);
  }

  function notFound(tab, word) {
    const what = tab === "dictionary" ? "No Definition Found" : "No Article Found";
    const where = tab === "dictionary" ? "Wiktionary has no entry" : "Wikipedia has no article";
    return `<h2 class="dict-word">${esc(shortTerm(word))}</h2>
      <p class="dict-summary"><strong>${what}</strong><br>${where} for this in English. In this mockup, only “lectern” has one.</p>`;
  }

  function setDictTab(tab) {
    const popover = $("dictionary");
    popover.querySelectorAll("[data-dict]").forEach((b) => {
      b.setAttribute("aria-pressed", String(b.dataset.dict === tab));
      b.setAttribute("aria-selected", String(b.dataset.dict === tab));
    });
    popover.querySelectorAll("[data-dict-page]").forEach((p) => p.classList.toggle("active", p.dataset.dictPage === tab));
    $("dict-source").textContent = tab === "dictionary" ? "From Wiktionary, in English" : "From Wikipedia, in English";
    $("dict-open").textContent = tab === "dictionary" ? "Open in Browser" : "Read on Wikipedia";
  }

  // With no color, a highlight takes the last one used (H, N, the menu).
  function textCommand(command, color = lastColor) {
    const range = selectedRange;
    const text = selectedText;
    closeTextPopovers();
    if (!range && ["highlight", "note", "dictionary", "web", "copy", "copy-quote"].includes(command)) return;
    switch (command) {
      case "highlight":
      case "note": {
        const mock = article.querySelector(".mock-selection");
        let marks;
        if (mock && range.intersectsNode(mock)) {
          mock.className = "highlight";
          marks = [mock];
        } else {
          unwrap(".mock-selection");
          marks = wrapRange(range, "highlight");
        }
        lastColor = color;
        marks.forEach((mark) => { mark.dataset.color = color; });
        window.getSelection().removeAllRanges();
        selectedRange = null;
        if (command === "note") Mockup.toast("The note editor is in the annotations mockup");
        break;
      }
      case "dictionary":
        lookUp(command, range);
        break;
      case "web":
        Mockup.toast(`Opens a web search for “${shortTerm(text)}” in the browser`);
        break;
      case "copy":
        Mockup.toast("Copied");
        break;
      case "copy-quote":
        Mockup.toast("Quote copied, with the author, title and link");
        break;
      default:
    }
  }

  // --- The list and the sections (stand-ins) ---------------------------------------

  let artId = 0;
  const ART = {
    // Lead images from shell.html: small flat compositions standing in for photos.
    stand: (i) => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><defs><linearGradient id="a${i}" x2="0" y2="1"><stop offset="0" stop-color="#ffbe6f"/><stop offset="1" stop-color="#f66151"/></linearGradient></defs><rect width="64" height="64" fill="url(#a${i})"/><path d="M15 25l32-8 2.5 8.5-32 8z" fill="#63452c"/><path d="M19 24.5l12-3 1 3.5-12 3zM33 21l12-3 1 3.5-12 3z" fill="#fff" opacity=".9"/><path d="M30.5 32h5l3 23h-11z" fill="#865e3c"/><rect x="21" y="54" width="24" height="5" rx="1.5" fill="#63452c"/></svg>`,
    web: (i) => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#99c1f1"/><g stroke="#fff" stroke-width="1.5" opacity=".8"><path d="M14 18L32 30 50 14M32 30L20 48 44 50 32 30M50 14L56 36 44 50"/></g><g fill="#fff"><circle cx="14" cy="18" r="4"/><circle cx="50" cy="14" r="3"/><circle cx="32" cy="30" r="5"/><circle cx="20" cy="48" r="3.5"/><circle cx="44" cy="50" r="4"/><circle cx="56" cy="36" r="2.5"/></g><circle cx="32" cy="30" r="2" fill="#1a5fb4"/></svg>`,
    code: (i) => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#241f31"/><g stroke-width="4" stroke-linecap="round"><path d="M10 14h14" stroke="#c061cb"/><path d="M28 14h18" stroke="#62a0ea"/><path d="M16 23h22" stroke="#57e389"/><path d="M16 32h10" stroke="#f8e45c"/><path d="M30 32h20" stroke="#62a0ea"/><path d="M22 41h18" stroke="#ffa348"/><path d="M16 50h8" stroke="#c061cb"/><path d="M10 59h12" stroke="#57e389"/></g></svg>`,
    winter: (i) => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><defs><linearGradient id="a${i}" x2="0" y2="1"><stop offset="0" stop-color="#a7c6ec"/><stop offset="1" stop-color="#f6f5f4"/></linearGradient></defs><rect width="64" height="64" fill="url(#a${i})"/><circle cx="44" cy="22" r="8" fill="#fff"/><circle cx="44" cy="22" r="13" fill="#fff" opacity=".35"/><path d="M0 50l16-20 10 12 12-18 26 26v14H0z" fill="#77767b"/><path d="M16 30l5 6-4-1-3 2zM38 24l6 9-5-2-4 2z" fill="#fff"/><path d="M0 56l20-8 18 6 26-6v16H0z" fill="#fff"/></svg>`,
    type: (i) => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#f6f5f4"/><path d="M4 46h56" stroke="#e01b24" stroke-width="1.5"/><path d="M4 22h56" stroke="#e01b24" stroke-width="1" opacity=".4"/><text x="31" y="46" text-anchor="middle" font-family="Noto Serif Display, Noto Serif, serif" font-size="40" font-weight="700" fill="#241f31">Ag</text></svg>`,
  };

  const ROWS = [
    { id: "a1", title: "In Praise of the Reading Stand", source: "Field Notes", tile: "#3a944a", author: "Ines Carvalho", tags: ["design", "history"], date: "Today", art: "stand", open: true },
    { id: "a2", title: "The Small Web Is Having a Moment", source: "Low Tech Review", tile: "#ed5b00", author: "Tomás Reyes", minutes: 9, progress: 0.45, tags: ["web", "culture"], date: "Today", fav: true, art: "web" },
    { id: "a3", title: "What Compilers Taught Me About Patience", source: "Kernel Notes", tile: "#6f8396", author: "Priya Raman", minutes: 15, progress: 0.8, tags: ["programming", "rust"], date: "Yesterday", art: "code" },
    { id: "a4", title: "A Field Guide to Winter Light", source: "The Slow Lens", tile: "#9141ac", author: "Henrik Lund", minutes: 6, progress: 1, tags: ["photography"], date: "Yesterday", fav: true, art: "winter" },
    { id: "a5", title: "Why Paper Maps Still Win in the Mountains", source: "Trail & Ledger", tile: "#986a44", author: "Mira Okafor", minutes: 11, progress: 0, tags: ["outdoors"], date: "Dec 8" },
    { id: "a8", title: "How Typefaces Get Their Names", source: "Specimen", tile: "#e62d42", author: "Ada Lindqvist", minutes: 10, progress: 0.2, tags: ["typography", "design"], date: "Dec 6", fav: true, art: "type" },
  ];

  function rowFooter(row, f) {
    const progress = row.open ? f : row.progress;
    const total = row.open ? minutes : row.minutes;
    let time;
    if (progress >= 0.995) time = `<svg class="icon small done" aria-hidden="true"><use href="#i-object-select"/></svg><span class="time done">Finished</span>`;
    else if (progress > 0.002) time = `<span class="progress-ring" style="--value: ${progress.toFixed(2)}" aria-hidden="true"></span><span class="time started">${Math.max(1, Math.round((row.open ? readingTime : total) * (1 - progress)))} min left</span>`;
    else time = `<span class="time">${total} min</span>`;
    const chips = `<span class="chips">${row.tags.map((t) => `<span class="chip">${esc(t)}</span>`).join("")}</span>`;
    const star = row.fav ? '<svg class="icon star" role="img" aria-label="Favorite"><use href="#i-starred"/></svg>' : "";
    return `${time}${chips}<span class="spacer"></span>${star}<span class="date">${esc(row.date)}</span>`;
  }

  function renderStandIns() {
    const areas = [["Discover", "i-compass"], ["To Read", "i-user-bookmarks"], ["Documents", "i-text-x-generic", "My Documents"], ["Books", "i-book"]];
    $("area-switcher").innerHTML = areas.map(([label, name, title = label], i) => `<button role="tab" aria-selected="${i === 1}" title="${title} (Ctrl+${i + 1})">${icon(name)}<span>${label}</span></button>`).join("");
    const local = `<span class="not-synced" title="Only in Lectern" aria-label="Only in Lectern" role="img">${icon("i-cloud-disabled")}</span>`;
    const sidebarRow = (label, name, count, selected = false, mark = "") => `<button class="sidebar-row" role="option" aria-selected="${selected}">${icon(name)}<span class="label">${label}</span>${mark}${count ? `<span class="count">${count}</span>` : ""}${icon("i-go-next", "icon arrow")}</button>`;
    $("sections").innerHTML = `
      <div class="sidebar-section"><div class="sidebar-items">${sidebarRow("Inbox", "i-inbox", 12, true)}${sidebarRow("Favorites", "i-starred", 5)}${sidebarRow("Archive", "i-box", 5)}</div></div>
      <div class="sidebar-section"><div class="sidebar-header"><span>Folders</span><button class="button image flat small" title="New Folder…" aria-label="New Folder…">${icon("i-list-add")}</button></div>
        <div class="sidebar-items">${sidebarRow("Long Reads", "i-folder", 3)}${sidebarRow("Programming", "i-folder", 3)}${sidebarRow("Cooking", "i-folder", 2)}${sidebarRow("Someday", "i-folder", 0, false, local)}</div></div>
      <div class="sidebar-section"><div class="sidebar-header"><span>Tags</span></div>
        <div class="sidebar-items">${sidebarRow("history", "i-tag", 4)}${sidebarRow("outdoors", "i-tag", 3)}${sidebarRow("programming", "i-tag", 3)}${sidebarRow("cooking", "i-tag", 2)}${sidebarRow("design", "i-tag", 2)}<button class="sidebar-row more">Show All Tags (17)</button></div></div>`;
    $("list").innerHTML = ROWS.map((row) => {
      artId += 1;
      const thumb = row.art ? `<div class="thumbnail" aria-hidden="true">${ART[row.art](`r${artId}`)}</div>` : "";
      return `<div class="item-row${thumb ? "" : " no-thumb"}" role="option" tabindex="${row.open ? 0 : -1}" aria-selected="${!!row.open}" data-row="${row.id}">
        <div class="item-meta"><span class="favicon" style="--tile: ${row.tile}" aria-hidden="true">${esc(row.source.replace(/^The /, "")[0])}</span><span class="source">${esc(row.source)}</span><span class="author">${esc(row.author)}</span></div>
        <div class="item-title">${esc(row.title)}</div>
        ${thumb}
        <div class="item-footer">${rowFooter(row, 0)}</div>
      </div>`;
    }).join("");
  }

  function updateRow(f) {
    const footer = document.querySelector('[data-row="a1"] .item-footer');
    if (footer) footer.innerHTML = rowFooter(ROWS[0], f);
  }

  // --- Clicks ------------------------------------------------------------------------

  let favorite = false;

  document.addEventListener("click", (event) => {
    const t = event.target;

    const go = t.closest("[data-goto]");
    if (go) return showPage(go.dataset.goto);

    const bg = t.closest(".bg-swatches [data-bg]");
    if (bg) { s.bg = bg.dataset.bg; return apply(); }

    const size = t.closest("[data-size]");
    if (size) return stepSize(Number(size.dataset.size));

    const layout = t.closest("[data-layout]");
    if (layout) { s.layout = layout.dataset.layout; return apply(); }

    const spin = t.closest("[data-spin]");
    if (spin) {
      const def = SPINS.find((x) => x.key === spin.dataset.spin);
      s[def.key] = clamp(+(s[def.key] + Number(spin.dataset.dir) * def.step).toFixed(2), def.min, def.max);
      return apply();
    }

    const toggle = t.closest("[data-switch]");
    if (toggle) { s[toggle.dataset.switch] = !s[toggle.dataset.switch]; return apply(); }

    const remove = t.closest("[data-remove-font]");
    if (remove) {
      const index = CUSTOM_FONTS.findIndex((f) => f.id === remove.dataset.removeFont);
      if (index >= 0) CUSTOM_FONTS.splice(index, 1);
      if (!allTextFonts().some((f) => f.id === s.font)) s.font = DEFAULTS.font;
      if (s.headingFont !== "same" && !allTextFonts().some((f) => f.id === s.headingFont)) s.headingFont = "same";
      return apply();
    }

    const fontChoice = t.closest(".font-row");
    if (fontChoice) {
      const target = fontChoice.closest(".font-list").dataset.target;
      s[target] = fontChoice.dataset.font;
      return apply();
    }

    const dictTab = t.closest("[data-dict]");
    if (dictTab) return setDictTab(dictTab.dataset.dict);

    const row = t.closest("[data-row]");
    if (row && row.dataset.row !== "a1") return Mockup.toast("This mockup opens one article; the shell mockup has the rest");

    if (t.closest("#back-button")) return Mockup.shell.back();
    if (t.closest("#reading-button")) showPage("main");
    if (t.closest("#page-prev")) return turn(rtl() ? 1 : -1);
    if (t.closest("#page-next")) return turn(rtl() ? -1 : 1);

    const command = t.closest("[data-command]");
    if (command) runCommand(command.dataset.command, command.dataset.color);
  });

  function runCommand(command, color) {
    switch (command) {
      case "find": return setFindOpen(!$("find-bar").classList.contains("open"));
      case "fullscreen": return setFullscreen(!fullscreen(), true);
      case "zen": return setZen(!zen(), true);
      case "archive": return Mockup.toast("Article archived", { action: "Undo" });
      case "favorite":
        favorite = !favorite;
        document.querySelectorAll("[data-command='favorite']").forEach((b) => {
          b.setAttribute("aria-pressed", String(favorite));
          b.innerHTML = icon(favorite ? "i-starred" : "i-star");
        });
        return undefined;
      case "delete": return Mockup.toast("Article deleted", { action: "Undo" });
      case "copy-link": return Mockup.toast("Link copied");
      case "open-browser": return Mockup.toast("Opens the article in the browser");
      case "preferences": return Mockup.toast("Opens Preferences, on the Reading page");
      case "shortcuts": return Mockup.toast("Opens Keyboard Shortcuts");
      case "annotations": return Mockup.toast("The annotations mockup has the panel");
      case "next-item": return Mockup.toast("Opens the next article of the list");
      case "previous-item": return Mockup.toast("Opens the previous article of the list");
      case "choose-font": return Mockup.toast("Opens the system font chooser (GtkFontDialog)");
      case "import-font": return Mockup.toast("Opens the file chooser for TTF, OTF and WOFF2 files");
      case "reset-layout":
        LAYOUT_KEYS.forEach((key) => { s[key] = DEFAULTS[key]; });
        return apply();
      default: return textCommand(command, color);
    }
  }

  // A click on a button of the bars leaves the focus in the page, so the
  // keys go on working there (focus-on-click is off in GTK).
  document.addEventListener("mousedown", (event) => {
    if (event.target.closest(".reader-header .button, .bottom-bar .button, .page-turn, .leave-zen, #selection-bar button")) event.preventDefault();
  });

  $("dict-open").addEventListener("click", () => Mockup.toast("Opens the entry in the browser"));

  // --- Keyboard ----------------------------------------------------------------------

  // Esc is handled whole here, before mockup.js closes a popover on its own.
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    event.preventDefault();
    event.stopImmediatePropagation();
    escape();
  }, true);

  function openSettings() {
    if (zen()) return; // no bars, so nothing to point at
    revealBars(true);
    showPage("main");
    Mockup.openPopover("reading-popover");
    $("reading-popover").querySelector("[role='radio'][aria-checked='true']").focus();
  }

  // With Ctrl, from anywhere in the window.
  const CTRL_KEYS = {
    f: () => setFindOpen(true),
    "=": () => stepSize(1),
    "+": () => stepSize(1),
    "-": () => stepSize(-1),
    0: () => stepSize(0),
    o: () => runCommand("open-browser"),
    l: () => runCommand("copy-link"),
    ",": () => runCommand("preferences"),
    "?": () => runCommand("shortcuts"),
  };
  // One key, and only while the focus is in the page.
  const PAGE_KEYS = {
    j: () => runCommand("next-item"),
    k: () => runCommand("previous-item"),
    a: () => runCommand("archive"),
    l: () => runCommand("favorite"),
    t: () => { revealBars(true); Mockup.openPopover("tags-popover"); },
    r: openSettings,
    z: () => setZen(!zen(), true),
    Delete: () => runCommand("delete"),
  };
  const SELECTION_KEYS = { n: "note", d: "dictionary", h: "highlight", 1: "highlight", 2: "highlight", 3: "highlight", 4: "highlight", 5: "highlight" };

  // The focus is in the page: not in an entry, a button, a switch or a
  // popover. The selection bar is the exception: it leaves the focus there.
  function focusInPage(target) {
    if (document.querySelector(".popover.open:not(#selection-bar)")) return false;
    return target === document.body || target === document.documentElement || !!target.closest("#reader-view");
  }

  document.addEventListener("keydown", (event) => {
    const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
    const ctrl = event.ctrlKey || event.metaKey;
    const act = (action) => { event.preventDefault(); action(); };
    if (key === "F11") return act(() => setFullscreen(!fullscreen(), true));
    // The main menu is in the list's header; with the article alone, F10
    // brings the header back and opens its menu.
    if (key === "F10" && fullscreen() && !zen()) return act(() => { revealBars(true); Mockup.openPopover("more-menu"); $("more-menu").querySelector(".menu-item").focus(); });
    if (event.altKey) return key === "ArrowLeft" && Mockup.media.narrow.matches ? act(() => Mockup.shell.back()) : undefined;
    if (ctrl && event.shiftKey && key === "c") return selectedText ? act(() => runCommand("copy-quote")) : undefined;
    if (ctrl && event.shiftKey && key === "a") return act(() => runCommand("annotations"));
    if (ctrl && key === "g") return $("find-bar").classList.contains("open") ? act(() => nextMatch(event.shiftKey ? -1 : 1)) : undefined;
    if (ctrl) return CTRL_KEYS[key] && (!event.shiftKey || "+?=".includes(key)) ? act(CTRL_KEYS[key]) : undefined;
    if (!focusInPage(event.target)) return undefined;

    const own = event.target.closest(".table-scroll, pre"); // a focused table or block of code scrolls itself
    const forward = rtl() ? "ArrowLeft" : "ArrowRight";
    const backward = rtl() ? "ArrowRight" : "ArrowLeft";
    const next = key === "PageDown" || (key === " " && !event.shiftKey);
    const previous = key === "PageUp" || (key === " " && event.shiftKey);
    if (atEnd() && (next || (key === forward && s.layout !== "scrolled" && !own))) return act(finish);
    if (s.layout !== "scrolled") {
      if (next || (key === forward && !own)) return act(() => turn(1));
      if (previous || (key === backward && !own)) return act(() => turn(-1));
      if (key === "Home") return act(() => setPage(0));
      if (key === "End") return act(() => setPage(pageCount - 1));
    }
    const selection = window.getSelection();
    const hasSelection = selection.rangeCount && !selection.isCollapsed && article.contains(selection.getRangeAt(0).commonAncestorContainer);
    if (hasSelection && SELECTION_KEYS[key]) {
      selectedRange = selection.getRangeAt(0).cloneRange();
      selectedText = selection.toString().trim();
      return act(() => textCommand(SELECTION_KEYS[key], HIGHLIGHT_COLORS[Number(key) - 1]));
    }
    return PAGE_KEYS[key] && !event.shiftKey ? act(PAGE_KEYS[key]) : undefined;
  });

  // --- Start, from the URL ---------------------------------------------------------

  function readParams() {
    const p = (name) => params.get(name);
    if (["system", "light", "sepia", "dark", "black"].includes(p("bg"))) s.bg = p("bg");
    if (["scrolled", "paged", "two"].includes(p("layout"))) s.layout = p("layout");
    if (allTextFonts().some((f) => f.id === p("font"))) s.font = p("font");
    if (p("heading") && [SAME_AS_TEXT, ...allTextFonts()].some((f) => f.id === p("heading"))) s.headingFont = p("heading");
    if (SIZES.includes(Number(p("size")))) s.size = Number(p("size"));
    if (p("lineheight")) s.lineHeight = clamp(Number(p("lineheight")), 1.2, 2.2);
    if (p("paragraph")) s.paragraph = clamp(Number(p("paragraph")), 0, 2);
    if (p("width")) s.width = clamp(Number(p("width")), 45, 90);
    if (p("margins")) s.margins = clamp(Number(p("margins")), 12, 72);
    if (p("justify") === "on") s.justify = true;
    if (p("hyphens") === "off") s.hyphenate = false;
  }

  // Mark a span of the article as selected, for screenshots of the
  // selection bar, the dictionary and the context menu.
  function mockSelect(element) {
    const range = document.createRange();
    range.selectNodeContents(element);
    const [mark] = wrapRange(range, "mock-selection");
    const markRange = document.createRange();
    markRange.selectNodeContents(mark);
    selectedRange = markRange;
    selectedText = mark.textContent;
    return markRange;
  }

  function highlightSample() {
    const target = [...body.querySelectorAll("p")][2];
    if (!target) return;
    const node = textNodes(target).find((n) => n.nodeValue.includes("Take the work of holding away"));
    if (!node) return;
    const start = node.nodeValue.indexOf("Take the work of holding away");
    const range = document.createRange();
    range.setStart(node, start);
    range.setEnd(node, node.nodeValue.indexOf("opens up.") + "opens up.".length);
    wrapRange(range, "highlight").forEach((mark) => { mark.dataset.color = lastColor; });
  }

  // States that point at the text, placed again once the fonts are in.
  let placeState = () => {};

  // Another article, from a template of the page.
  function loadContent(template) {
    const { title, dek, author } = template.dataset;
    article.lang = template.lang || "en";
    article.dir = template.dir || "ltr";
    $("reader-title").textContent = title;
    article.querySelector(".reader-title").textContent = title;
    article.querySelector(".reader-dek").textContent = dek;
    article.querySelector(".reader-byline > .author").textContent = author;
    body.replaceChildren(template.content.cloneNode(true));
    const end = document.createElement("span");
    end.id = "article-end";
    ([...body.querySelectorAll("p, li")].pop() || body).append(end);
    Object.assign(ROWS[0], { title, author });
  }

  function start() {
    readParams();
    const other = $(`content-${params.get("content")}`);
    if (other) loadContent(other);
    renderStandIns();
    renderSpinRows();
    const words = body.textContent.trim().split(/\s+/).length;
    readingTime = words / WORDS_PER_MINUTE;
    minutes = Math.max(1, Math.round(readingTime));
    $("read-time").textContent = `${minutes} min read`;
    ROWS[0].minutes = minutes;

    if (params.get("sidebar") === "hidden") Mockup.shell.setSidebar(false);
    if (params.get("sidebar") === "open") Mockup.shell.setSidebar(true);
    if (params.get("mode") === "fullscreen") shell.classList.add("fullscreen");
    if (params.get("mode") === "zen") shell.classList.add("zen");
    if (params.get("highlight") === "on") highlightSample();
    apply();
    if (fullscreen() && params.get("bars") === "shown") revealBars(true);

    const select = params.get("select");
    const dict = params.get("dict");
    const menu = params.get("menu");
    const findText = params.get("find");
    const settings = params.get("settings");
    const toast = params.get("toast");

    let anchor = null;
    if (select === "quote") anchor = mockSelect($("quote-text"));
    else if (select === "word" || dict || menu) anchor = mockSelect($("word-lectern"));
    if (findText !== null) {
      $("find-bar").classList.add("open");
      pane.classList.add("find-open");
      document.querySelectorAll("[data-command='find']").forEach((b) => b.setAttribute("aria-pressed", "true"));
      findInput.value = findText;
      relayout();
    }

    placeState = () => {
      measure();
      relayout(0);
      if (params.get("page")) setPage(Number(params.get("page")) - 1, false);
      if (params.get("scroll")) {
        view.scrollTop = Number(params.get("scroll")) * (view.scrollHeight - view.clientHeight);
        updateProgress();
      }
      if (findText !== null) find(findText, Number(params.get("match") || 1) - 1);
      if (anchor) {
        const mark = anchor.startContainer.nodeType === Node.ELEMENT_NODE ? anchor.startContainer : anchor.startContainer.parentElement;
        reveal(mark, dict ? 0.62 : 0.5);
        if (dict) lookUp(dict === "wikipedia" ? "wikipedia" : "dictionary", anchor);
        else if (menu === "context") {
          const r = mark.getBoundingClientRect();
          openContextMenu(r.left + r.width * 0.6, r.bottom - 4, anchor);
        } else showSelectionBar(anchor);
      }
      if (s.layout === "scrolled") updateProgress();
      if (settings) {
        Mockup.openPopover("reading-popover");
        showPage(PAGE_DEPTH[settings] !== undefined ? settings : "main");
      }
    };
    placeState();
    focusPage();
    if (toast === "zen") Mockup.toast("Press Esc to leave Zen mode", { sticky: true });
    if (toast === "font-missing") Mockup.toast("“Vollkorn” is missing; showing Literata", { action: "Choose Font…", sticky: true });
  }

  // mockup.js runs its own load handler first (theme, popover, tooltip).
  window.addEventListener("load", () => {
    start();
    document.fonts.ready.then(() => placeState());
  });
})();
