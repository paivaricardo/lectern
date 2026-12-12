/*
 * SPDX-FileCopyrightText: 2026 Ricardo Paiva
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

/*
 * Lectern design mockups: the preferences mockup's behaviour.
 *
 * Loaded after mockup.js, whose global `Mockup` gives the theme, tooltips,
 * popovers and toasts. This file opens and closes the dialogs, switches
 * pages and subpages, searches, and plays the states of the rows. Nothing
 * is stored and nothing leaves the page: "connecting" is a timer, and the
 * text typed decides how it ends.
 *
 *   Personal Token   fewer than 8 characters: refused; starting with
 *                    "offline": no connection; with "down": Instapaper does
 *                    not answer; with "other", after Disconnect or with a
 *                    token that stopped working: a different account.
 *   Server Address   with "down" in it: does not answer; with "blog": no
 *                    feed service there.
 *   API Password     fewer than 8 characters: refused.
 *
 * The URL parameters are listed at the top of preferences.html.
 */

(function () {
  "use strict";

  const { params } = Mockup;
  const $ = (id) => document.getElementById(id);
  const all = (selector, from = document) => [...from.querySelectorAll(selector)];
  const icon = (name) => `<svg class="icon" aria-hidden="true"><use href="#${name}"/></svg>`;
  const shell = $("shell");

  const state = {
    dialog: null, // "preferences", "shortcuts" or null
    page: "accounts",
    instapaper: "disconnected", // disconnected, connecting, refused, connected
    account: "helena.varga@example.org",
    kept: false, // the account above is disconnected, its articles are local copies
    expired: false, // the account above is connected, but its token stopped working
    sync: true,
    feeds: null, // the connected service and server, or null
    feedsStatus: "idle", // idle, connecting, refused, badaddress, noservice
  };

  // --- The window behind ---------------------------------------------------

  // The first articles of the shell mockup.
  const ITEMS = [
    { source: "Field Notes", tile: "green", author: "Ines Carvalho", title: "In Praise of the Reading Stand", time: "4 min", tags: ["design", "history"], date: "Today", selected: true },
    { source: "Low Tech Review", tile: "orange", author: "Tomás Reyes", title: "The Small Web Is Having a Moment", left: "5 min left", value: 0.45, tags: ["web", "culture"], date: "Today" },
    { source: "Kernel Notes", tile: "slate", author: "Priya Raman", title: "What Compilers Taught Me About Patience", left: "3 min left", value: 0.8, tags: ["programming", "rust"], date: "Yesterday" },
    { source: "Trail & Ledger", tile: "#986a44", author: "Mira Okafor", title: "Why Paper Maps Still Win in the Mountains", time: "11 min", tags: ["outdoors"], date: "Dec 8" },
    { source: "Workbench Weekly", tile: "blue", author: "Jonah Whitfield", title: "Maintenance Is a Feature", left: "7 min left", value: 0.15, tags: ["programming", "software"], date: "Dec 8" },
    { source: "Crumb Journal", tile: "yellow", author: "Lucía Ferrer", title: "Sourdough at Altitude: Notes from a Mountain Kitchen", time: "7 min", tags: ["cooking"], date: "Dec 7" },
    { source: "Specimen", tile: "red", author: "Ada Lindqvist", title: "How Typefaces Get Their Names", left: "8 min left", value: 0.2, tags: ["typography", "design"], date: "Dec 6" },
  ];

  $("list").innerHTML = ITEMS.map((item) => `
    <div class="item-row no-thumb" role="option" aria-selected="${Boolean(item.selected)}">
      <div class="item-meta"><span class="favicon" style="--tile: ${item.tile.startsWith("#") ? item.tile : `var(--accent-${item.tile})`}" aria-hidden="true">${item.source.replace("The ", "")[0]}</span><span class="source">${item.source.replace("&", "&amp;")}</span><span class="author">${item.author}</span></div>
      <div class="item-title">${item.title}</div>
      <div class="item-footer">${item.left ? `<span class="progress-ring" style="--value: ${item.value}"></span><span class="time started">${item.left}</span>` : `<span class="time">${item.time}</span>`}
        <span class="chips">${item.tags.map((tag) => `<span class="chip">${tag}</span>`).join("")}</span><span class="spacer"></span><span class="date">${item.date}</span></div>
    </div>`).join("");

  // --- Toasts --------------------------------------------------------------

  // AdwPreferencesDialog has its own toast overlay: a toast shows in the
  // open dialog, or in the window when there is none.
  function toast(title, options) {
    let overlay = document.querySelector(".toast-overlay");
    if (!overlay) {
      overlay = document.createElement("div");
      overlay.className = "toast-overlay";
    }
    const host = state.dialog ? $(`${state.dialog}-host`).querySelector(".dialog") : shell;
    host.append(overlay);
    Mockup.toast(title, options);
  }

  // Closes the toast, and with it the chance to undo. In the app, this is
  // when a disconnected account's secret leaves the keyring.
  function dismissToast() {
    all(".toast").forEach((element) => element.remove());
  }

  // --- Dialogs -------------------------------------------------------------

  function openDialog(name) {
    closeDialog();
    Mockup.closePopovers();
    state.dialog = name;
    const host = $(`${name}-host`);
    host.hidden = false;
    $("sidebar").inert = true;
    $("content").inert = true;
    const target = name === "shortcuts" ? $("shortcuts-search") : host.querySelector(".dialog");
    target.focus({ preventScroll: true });
  }

  function closeDialog() {
    if (!state.dialog) return;
    // Its toasts go with it, and so do an attempt to connect and what was
    // typed in the password fields.
    dismissToast();
    popSubpage();
    cancelInstapaper();
    $(`${state.dialog}-host`).hidden = true;
    state.dialog = null;
    setSearching(false);
    filterShortcuts("");
    $("sidebar").inert = false;
    $("content").inert = false;
  }

  function openPreferences(page) {
    openDialog("preferences");
    showPage(page || "accounts");
  }

  // --- Pages, subpages and search ------------------------------------------

  function showPage(name) {
    state.page = name;
    for (const page of ["accounts", "reading", "general"]) $(`page-${page}`).hidden = page !== name;
    $("page-search").hidden = true;
    all("[data-page]").forEach((button) => button.setAttribute("aria-selected", String(button.dataset.page === name)));
    syncUndershoot($(`page-${name}`));
  }

  function pushSubpage(name) {
    popSubpage();
    const page = $(`subpage-${name}`);
    page.hidden = false;
    page.classList.add("entering");
  }

  function popSubpage() {
    if (!$("subpage-feed-service").hidden) cancelFeeds();
    all(".nav-page[id^='subpage-']").forEach((page) => { page.hidden = true; });
  }

  function syncUndershoot(page) {
    page.closest(".toolbar-view").classList.toggle("undershoot-top", page.scrollTop > 0);
  }

  const title = (row) => row.querySelector(".row-title").textContent;

  // The results AdwPreferencesDialog lists: every row whose title or
  // subtitle matches, with its page and group as the subtitle.
  function search(text) {
    const query = text.trim().toLowerCase();
    const results = $("search-results");
    results.replaceChildren();
    for (const page of ["accounts", "reading", "general"]) $(`page-${page}`).hidden = Boolean(query) || page !== state.page;
    $("page-search").hidden = !query;
    if (!query) return;
    const list = document.createElement("div");
    list.className = "boxed-list";
    for (const page of ["accounts", "reading", "general"]) {
      for (const row of all(".row", $(`page-${page}`))) {
        if (row.hidden || row.closest("[hidden]:not(.preferences-page)") || !row.querySelector(".row-title")) continue;
        const subtitle = row.querySelector(".row-subtitle");
        const haystack = `${title(row)} ${subtitle ? subtitle.textContent : ""}`.toLowerCase();
        if (!haystack.includes(query)) continue;
        const group = row.closest(".group").querySelector(".group-title");
        const pageName = page[0].toUpperCase() + page.slice(1);
        const result = document.createElement("button");
        result.className = "row activatable";
        result.innerHTML = '<span class="row-text"><span class="row-title"></span><span class="row-subtitle"></span></span>';
        result.querySelector(".row-title").textContent = title(row);
        result.querySelector(".row-subtitle").textContent = group ? `${pageName} → ${group.textContent}` : pageName;
        result.addEventListener("click", () => {
          setSearching(false);
          showPage(page);
          row.scrollIntoView({ block: "center" });
        });
        list.append(result);
      }
    }
    if (list.children.length) results.append(list);
    else results.innerHTML = noResults();
  }

  function noResults() {
    return `<div class="status-page compact"><svg class="icon status-icon" aria-hidden="true"><use href="#i-edit-find"/></svg><div class="status-text"><h2 class="status-title">No Results Found</h2><p class="status-description">Try a different search</p></div></div>`;
  }

  function setSearching(on) {
    $("prefs-header").classList.toggle("searching", on);
    $("prefs-search-button").setAttribute("aria-pressed", String(on));
    if (on) {
      $("prefs-search").focus();
    } else {
      $("prefs-search").value = "";
      search("");
    }
  }

  // --- Accounts: what both services share ----------------------------------

  // A new attempt, a cancelled one or a closed dialog makes the answer of an
  // older attempt worthless.
  const attempts = { instapaper: 0, feeds: 0 };

  function attempt(service, then) {
    attempts[service] += 1;
    const mine = attempts[service];
    window.setTimeout(() => { if (attempts[service] === mine) then(); }, 1200);
  }

  function peek(row, show) {
    const button = row.querySelector("[data-action='peek']");
    const label = show ? "Hide Password" : "Show Password";
    row.querySelector("input").type = show ? "text" : "password";
    // mockup.js holds the tooltip in data-tooltip while the pointer is here.
    delete button.dataset.tooltip;
    button.setAttribute("title", label);
    button.setAttribute("aria-label", label);
    button.innerHTML = icon(show ? "i-view-conceal" : "i-view-reveal");
  }

  // Secrets live in the keyring. The fields forget them on success and when
  // the dialog closes, and go back to bullets.
  function clearSecret(row) {
    row.querySelector("input").value = "";
    peek(row, false);
  }

  // An address may come without its scheme: https is assumed.
  function parseAddress(text) {
    const value = text.trim();
    try {
      const url = new URL(/^[a-z][a-z0-9+.-]*:/i.test(value) && !/^[^/]*:\d/.test(value) ? value : `https://${value}`);
      return ["http:", "https:"].includes(url.protocol) ? url : null;
    } catch {
      return null;
    }
  }

  // --- Accounts: Instapaper ------------------------------------------------

  const INTRO = "Sync To Read with Instapaper’s apps on your phone and on the web.";

  // Why an attempt failed. Only a refusal marks the token as wrong.
  const INSTAPAPER_FAILURES = {
    refused: "Instapaper did not accept this token",
    offline: "You’re offline",
    down: "Instapaper is not answering",
  };

  function renderInstapaper() {
    const connected = state.instapaper === "connected";
    const busy = state.instapaper === "connecting";
    const account = connected || state.expired;

    $("instapaper-account").hidden = !account;
    $("row-sync").hidden = !connected;
    $("get-token").hidden = connected;
    $("row-token").hidden = connected;
    $("instapaper-connect").hidden = connected;
    $("instapaper-disconnect").hidden = !account;

    $("instapaper-name").textContent = state.account;
    $("instapaper-description").textContent = connected ? INTRO
      : state.expired ? "The token was replaced or revoked on Instapaper’s site. Connect with a new one to sync again. Nothing is lost: 5 changes wait to be sent."
        : state.kept ? `The articles from ${state.account} stay in Lectern as local copies. Connect the same account to sync them again: 5 changes wait to be sent.`
          : `${INTRO} Lectern keeps the token in your keyring.`;

    $("row-token").classList.toggle("error", state.instapaper === "refused");
    $("row-token").classList.toggle("insensitive", busy);
    $("entry-token").disabled = busy;
    const button = $("instapaper-connect");
    button.disabled = busy || !$("entry-token").value;
    // AdwButtonRow takes icons but no spinner: the spinner is a suffix of the
    // token's row.
    button.firstElementChild.textContent = busy ? "Connecting…" : state.expired ? "Connect Again" : "Connect";
    $("token-spinner").hidden = !busy;

    $("switch-sync").setAttribute("aria-checked", String(state.sync));
    $("sync-subtitle").textContent = state.sync
      ? "Articles you save also go to Instapaper. Progress, favorites, archive, tags and highlights sync both ways."
      : "Nothing goes to Instapaper. What you change in its articles waits until you turn this on again.";
    $("instapaper-sync").hidden = state.expired;
    $("instapaper-sync").disabled = !state.sync;
    $("instapaper-warning").hidden = !state.expired;
    $("instapaper-status").textContent = state.expired ? "Instapaper no longer accepts the token"
      : state.sync ? "Last synced 2 minutes ago" : "Not syncing";

    const syncing = connected && state.sync;
    $("status-text").textContent = state.expired ? "Instapaper needs a new token"
      : syncing ? "Synced with Instapaper" : connected ? "Not syncing with Instapaper" : "Not connected to Instapaper";
    $("status-detail").textContent = state.expired ? "5 changes wait to be sent" : syncing ? "2 minutes ago" : "To Read stays in Lectern";
    $("status-sync").hidden = !syncing;
    $("status-fix").hidden = !state.expired;
    // Someday is only in Lectern, which matters while an account is connected.
    $("folder-mark").hidden = !connected && !state.expired;
    // Without sync there is nowhere else to save to: Save is a plain button.
    $("save-hint").hidden = !syncing && !state.expired;
    $("save-hint").textContent = state.expired ? "Goes to Instapaper once it is connected again" : "Also goes to Instapaper";
    $("save-more").hidden = !syncing && !state.expired;
    $("mock-connected").setAttribute("aria-checked", String(connected));
  }

  function setInstapaper(value) {
    state.instapaper = value;
    renderInstapaper();
  }

  // A new connection closes the Undo toast first, which ends the
  // disconnection: Undo can never bring back an account over another one.
  function connectInstapaper() {
    const token = $("entry-token").value;
    dismissToast();
    setInstapaper("connecting");
    attempt("instapaper", () => {
      if (token.startsWith("offline")) failInstapaper("offline");
      else if (token.startsWith("down")) failInstapaper("down");
      else if (token.length < 8) failInstapaper("refused");
      else if (token.startsWith("other") && (state.kept || state.expired)) askToReplace();
      else acceptInstapaper(state.account);
    });
  }

  // The token stays in its field, so it can be corrected or tried again.
  function failInstapaper(reason, options = {}) {
    setInstapaper(reason === "refused" ? "refused" : "disconnected");
    toast(INSTAPAPER_FAILURES[reason], reason === "refused" ? options : { sticky: true, action: "Try Again", onAction: connectInstapaper });
  }

  function acceptInstapaper(account) {
    clearSecret($("row-token"));
    Object.assign(state, { account, kept: false, expired: false, sync: true });
    setInstapaper("connected");
  }

  // Closing the dialog gives up an attempt and discards the token.
  function cancelInstapaper() {
    attempts.instapaper += 1;
    $("alert-host").hidden = true;
    $("preferences-host").inert = false;
    clearSecret($("row-token"));
    setInstapaper(state.instapaper === "connected" ? "connected" : "disconnected");
  }

  // Connecting another account removes the previous one's articles, so it
  // asks first (DEC-053). Cancel changes nothing.
  function askToReplace() {
    $("alert-host").hidden = false;
    $("preferences-host").inert = true;
    $("alert-host").querySelector("[data-response='cancel']").focus({ preventScroll: true });
  }

  function answer(response) {
    cancelInstapaper();
    if (response === "replace") acceptInstapaper("milo.duarte@example.org");
  }

  // Disconnect removes nothing (DEC-053), so it acts at once, with Undo.
  function disconnectInstapaper(options = {}) {
    const { sync, expired } = state;
    attempts.instapaper += 1;
    clearSecret($("row-token"));
    Object.assign(state, { kept: true, expired: false });
    setInstapaper("disconnected");
    toast("Instapaper disconnected", {
      ...options,
      action: "Undo",
      onAction() {
        Object.assign(state, { kept: false, expired, sync });
        setInstapaper(expired ? "disconnected" : "connected");
      },
    });
  }

  function playSync(label) {
    const before = label.textContent;
    label.textContent = "Syncing…";
    window.setTimeout(() => { label.textContent = before.replace(/(L|, l)ast synced .*/, "$1ast synced just now"); }, 900);
  }

  // --- Accounts: the feed service ------------------------------------------

  const HINTS = {
    FreshRSS: "Use the API password from your FreshRSS profile, not the one you sign in with.",
    Miniflux: "Use the Google Reader user name and password from Miniflux’s integrations, not the ones you sign in with.",
  };

  function renderFeeds() {
    const service = combos.service.value;
    const status = state.feedsStatus;
    const busy = status === "connecting";
    $("feeds-hint").textContent = status === "badaddress" ? "The server address is a web address, such as https://rss.example.org."
      : status === "noservice" ? `There is no ${service} at this address. Use the address you open ${service} with in the browser.`
        : HINTS[service];
    $("feeds-sign-in").hidden = Boolean(state.feeds);
    $("feeds-account").hidden = !state.feeds;

    $("row-feeds-url").classList.toggle("error", status === "badaddress" || status === "noservice");
    $("row-feeds-user").classList.toggle("error", status === "refused");
    $("row-feeds-password").classList.toggle("error", status === "refused");
    combos.service.row.classList.toggle("insensitive", busy);
    for (const key of ["url", "user", "password"]) {
      $(`row-feeds-${key}`).classList.toggle("insensitive", busy);
      $(`entry-feeds-${key}`).disabled = busy;
    }
    $("feeds-spinner").hidden = !busy;
    const button = $("feeds-connect");
    button.firstElementChild.textContent = busy ? "Connecting…" : "Connect";
    button.disabled = busy || !parseAddress($("entry-feeds-url").value) || !$("entry-feeds-user").value || !$("entry-feeds-password").value;

    if (state.feeds) {
      $("feeds-server").textContent = state.feeds.server;
      $("feeds-status").textContent = `${state.feeds.service}, last synced 5 minutes ago`;
    }
    $("feeds-row-subtitle").textContent = state.feeds ? `${state.feeds.service} at ${state.feeds.server}` : "None. Lectern checks each site itself.";
  }

  function connectFeeds() {
    const service = combos.service.value;
    const server = parseAddress($("entry-feeds-url").value).hostname;
    dismissToast();
    state.feedsStatus = "connecting";
    renderFeeds();
    attempt("feeds", () => {
      if (server.includes("down")) failFeeds("unreachable");
      else if (server.includes("blog")) failFeeds("noservice");
      else if ($("entry-feeds-password").value.length < 8) failFeeds("refused");
      else {
        clearSecret($("row-feeds-password"));
        Object.assign(state, { feeds: { service, server }, feedsStatus: "idle" });
        renderFeeds();
      }
    });
  }

  // The fields keep what was typed. A server that does not answer is not a
  // wrong address: nothing turns red.
  function failFeeds(reason, options = {}) {
    const service = combos.service.value;
    state.feedsStatus = reason === "unreachable" ? "idle" : reason;
    renderFeeds();
    if (reason === "refused") toast(`${service} did not accept this user name or password`, options);
    if (reason === "noservice") toast(`No ${service} at this address`, options);
    if (reason === "unreachable") toast(`${parseAddress($("entry-feeds-url").value).hostname} is not answering`, { sticky: true, action: "Try Again", onAction: connectFeeds });
  }

  // Leaving the subpage, or the dialog, gives up an attempt.
  function cancelFeeds() {
    attempts.feeds += 1;
    clearSecret($("row-feeds-password"));
    state.feedsStatus = "idle";
    renderFeeds();
  }

  function disconnectFeeds() {
    const { feeds } = state;
    state.feeds = null;
    renderFeeds();
    toast("Feed service disconnected", { action: "Undo", onAction() { state.feeds = feeds; renderFeeds(); } });
  }

  // --- Reading -------------------------------------------------------------

  // The fonts of the reader (reader.md, "Fonts"), then the two the owner
  // added. Each name is drawn in its own face.
  const FACES = {
    Literata: "var(--font-literata)",
    "Source Serif 4": "var(--font-source-serif)",
    Newsreader: "var(--font-newsreader)",
    Charis: "var(--font-charis)",
    "Atkinson Hyperlegible Next": "var(--font-atkinson)",
    Inter: "var(--font-inter)",
    "System Font": "var(--font-family)",
    "Quire Serif": "P052, Georgia, serif",
    "Tidewater Sans": "Karla, Verdana, sans-serif",
    "System Monospace": "var(--monospace-font-family)",
  };

  // The ranges of the reader (reader.md, "Reading settings"): [values, how
  // one is written].
  const range = (min, max, step) => Array.from({ length: Math.round((max - min) / step) + 1 }, (_, i) => +(min + i * step).toFixed(2));
  const signed = (v) => (v === 0 ? "Normal" : v > 0 ? `+${v}%` : `−${-v}%`);
  const SPINS = {
    size: [[70, 80, 90, 100, 110, 120, 135, 150, 175, 200], (v) => `${v}%`],
    "line-height": [range(1.2, 2.2, 0.1), (v) => v.toFixed(1)],
    paragraph: [range(0, 2, 0.25), (v) => (v === 0 ? "Indent" : Number.isInteger(v) ? v.toFixed(1) : String(v))],
    "word-spacing": [range(-10, 50, 5), signed],
    "letter-spacing": [range(-2, 10, 1), signed],
    width: [range(45, 90, 5), (v) => `${v} characters`],
    margins: [range(12, 72, 12), (v) => `${v} px`],
    days: [range(1, 60, 1), String],
  };

  // The list of fonts opens after the page has loaded. A line in each face,
  // out of sight, makes the files part of that load, so the first paint of the
  // list (and of a screenshot) has them all.
  const faces = document.createElement("div");
  faces.className = "font-loader";
  faces.setAttribute("aria-hidden", "true");
  faces.innerHTML = Object.values(FACES).map((face) => `<span style="font-family: ${face.replace(/"/g, "'")}">Aa</span>`).join("");
  shell.append(faces);

  function setLayout(layout) {
    all("[data-layout]").forEach((button) => button.setAttribute("aria-pressed", String(button.dataset.layout === layout)));
  }

  function renderEngine() {
    const custom = combos.engine.value === "Custom";
    $("row-engine-url").hidden = !custom;
    $("engine-description").innerHTML = "Where Search the Web sends the text you select."
      + (custom ? " In the address, <code>%s</code> stands for that text." : "");
    $("row-engine-url").classList.toggle("error", !validEntry("entry-engine-url"));
  }

  // AdwEntryRow's Apply is never insensitive: while the text is not valid,
  // the app turns show-apply-button off, so it is simply not there.
  function validEntry(id) {
    const { value } = $(id);
    return Boolean(parseAddress(value)) && (id !== "entry-engine-url" || value.includes("%s"));
  }

  // The status icon beside Docling's address: hidden while the option is
  // off, a spinner while checking, then a check or a warning.
  function showDocling(result) {
    const status = $("docling-status");
    status.hidden = !result;
    status.className = `status-indicator ${result || ""}`;
    const label = { checking: "Looking for Docling…", ok: "Docling Is Running", warning: "No Docling Service at This Address" }[result] || "";
    status.setAttribute("title", label);
    status.setAttribute("aria-label", label);
    status.setAttribute("role", "img");
    status.innerHTML = result === "checking" ? '<span class="spinner"></span>' : result === "ok" ? icon("i-object-select") : icon("i-dialog-warning");
  }

  function checkDocling() {
    if ($("switch-docling").getAttribute("aria-checked") !== "true") {
      showDocling(null);
      return;
    }
    showDocling("checking");
    window.setTimeout(() => showDocling(/\/\/(localhost|127\.0\.0\.1):5001\/?$/.test($("entry-docling-url").value) ? "ok" : "warning"), 900);
  }

  // A typed number takes the nearest value of the range.
  function stepSpin(row, direction) {
    const [values, format] = SPINS[row.dataset.spin];
    const input = row.querySelector("input");
    const typed = Number.parseFloat(input.value.replace("−", "-")) || 0;
    const nearest = values.reduce((best, v, i) => (Math.abs(v - typed) < Math.abs(values[best] - typed) ? i : best), 0);
    input.value = format(values[Math.min(values.length - 1, Math.max(0, nearest + direction))]);
  }

  function renderFonts() {
    const names = all("#font-list [data-font]").filter((row) => !row.hidden).map((row) => row.dataset.font);
    $("fonts-row-subtitle").textContent = names.join(", ") || "None added";
    $("font-list").hidden = !names.length;
  }

  // --- Combo rows ----------------------------------------------------------

  const combos = {};

  all("[data-combo]").forEach((row) => {
    const key = row.dataset.combo;
    const label = row.querySelector(".combo-value");
    const popover = document.createElement("div");
    popover.className = "popover combo-popover";
    popover.id = `combo-${key}`;
    popover.setAttribute("role", "menu");
    popover.setAttribute("aria-label", title(row));
    const menu = document.createElement("div");
    menu.className = "menu";
    popover.append(menu);
    for (const option of row.dataset.options.split("|")) {
      const item = document.createElement("button");
      item.className = "menu-item";
      item.setAttribute("role", "menuitemradio");
      item.innerHTML = '<span class="label"></span>';
      item.firstChild.textContent = option;
      if (key.includes("font") && FACES[option]) item.firstChild.style.setProperty("--face", FACES[option]);
      item.addEventListener("click", () => combos[key].set(option));
      menu.append(item);
    }
    shell.append(popover);
    combos[key] = {
      row,
      popover,
      value: label.textContent,
      set(value) {
        this.value = value;
        label.textContent = value;
        if (key.includes("font")) label.style.fontFamily = FACES[value] || "";
        [...menu.children].forEach((item) => item.setAttribute("aria-checked", String(item.textContent === value)));
        if (key === "engine") renderEngine();
        if (key === "service") renderFeeds();
      },
    };
  });
  Object.values(combos).forEach((combo) => combo.set(combo.value));

  function openCombo(key) {
    const { row, popover } = combos[key];
    const suffix = row.querySelector(".combo-suffix");
    Mockup.openPopover(popover.id, suffix);
    popover.querySelector("[aria-checked='true']").focus({ preventScroll: true });
    row.setAttribute("aria-expanded", "true");
  }

  // --- The Save popover ----------------------------------------------------

  function save(local) {
    Mockup.closePopovers();
    $("save-url").value = "";
    toast(local ? "Article saved in Lectern" : "Article saved", { action: "Undo" });
  }

  // --- The shortcuts dialog ------------------------------------------------

  // [title, accelerator, subtitle]. Alternatives are separated by " | ".
  // The same table as in preferences.md, "Keyboard shortcuts", which follows
  // the spec that owns each key.
  const SHORTCUTS = [
    ["General", [
      ["Save an Article…", "Ctrl+N", "In To Read"],
      ["Sync Now", "Ctrl+R", "Instapaper, the feed service and your subscriptions"],
      ["Main Menu", "F10"],
      ["Preferences", "Ctrl+,"],
      ["Keyboard Shortcuts", "Ctrl+?"],
      ["Close One Thing at a Time", "Esc", "A popover, a search, a panel, Zen mode, then fullscreen"],
      ["Close Window", "Ctrl+W"],
      ["Quit", "Ctrl+Q"],
    ]],
    ["Navigation", [
      ["Discover", "Ctrl+1"],
      ["To Read", "Ctrl+2"],
      ["My Documents", "Ctrl+3"],
      ["Books", "Ctrl+4"],
      ["Toggle Sidebar", "F9"],
      ["Next Item", "J"],
      ["Previous Item", "K"],
      ["Open the Item", "Enter", "In the list"],
      ["Search", "Ctrl+F", "In the list"],
      ["Context Menu", "Menu | Shift+F10", "Of the folder, the site or the text in focus"],
      ["Back", "Alt+←"],
    ]],
    ["Items", [
      ["Archive", "A", "On an archived article, Move to Inbox"],
      ["Favorite", "L"],
      ["Edit Tags", "T"],
      ["Open in Browser", "Ctrl+O", "For a document, its original file"],
      ["Copy Link", "Ctrl+L"],
      ["Delete", "Del"],
    ]],
    ["Discover", [
      ["Save to To Read", "S"],
      ["Dismiss Item", "X"],
      ["Dismiss Seen Items", "Shift+X"],
      ["Undo", "Ctrl+Z", "The last action, then the ones before it"],
      ["Next Site with New Items", "Shift+J"],
      ["Previous Site with New Items", "Shift+K"],
      ["Open the Preview or Go Down One Page", "Space", "At the end of the preview, the next item"],
      ["Go Up One Page", "Shift+Space"],
      ["Close or Open a Group", "← | →", "In the sidebar"],
      ["Add a Subscription…", "Ctrl+N"],
    ]],
    ["Reading", [
      ["Scroll", "↑ | ↓", "In Scrolled"],
      ["Previous Page", "←", "In Paged and Two Columns"],
      ["Next Page", "→", "In Paged and Two Columns"],
      ["Next Screen or Page", "Space | Page Down"],
      ["Previous Screen or Page", "Shift+Space | Page Up"],
      ["Start of the Article", "Home"],
      ["End of the Article", "End"],
      ["Find in Article", "Ctrl+F"],
      ["Next Match", "Ctrl+G"],
      ["Previous Match", "Ctrl+Shift+G"],
      ["Reading Settings", "R"],
      ["Larger Text", "Ctrl+="],
      ["Smaller Text", "Ctrl+−"],
      ["Reset Text Size", "Ctrl+0"],
      ["Caret Browsing", "F7", "A cursor in the text, to select with the keyboard"],
      ["Fullscreen", "F11"],
      ["More Actions", "F10", "In fullscreen"],
      ["Zen Mode", "Z"],
    ]],
    ["Annotations", [
      ["Highlight", "H", "The selected text, in the last color used"],
      ["Highlight in a Color", "1 | 2 | 3 | 4 | 5", "Yellow, green, blue, pink, purple"],
      ["Add Note", "N"],
      ["Edit Note", "E"],
      ["Look Up", "D", "The selected text"],
      ["Copy", "Ctrl+C", "The selected text, or the passage of an annotation"],
      ["Copy Quote", "Ctrl+Shift+C", "With the author, the title and the link"],
      ["Next Annotation", "]"],
      ["Previous Annotation", "["],
      ["Open the Annotation", "Enter", "With a highlight in focus"],
      ["Toggle Annotations", "Ctrl+Shift+A"],
      ["Go to Passage", "Enter", "In the panel"],
      ["Delete Annotation", "Del", "In the panel"],
    ]],
    ["Note Editor", [
      ["Add Text", "Ctrl+Shift+T"],
      ["Add Image", "Ctrl+Shift+P"],
      ["Add Sketch", "Ctrl+Shift+S"],
      ["Add Mind Map", "Ctrl+Shift+M"],
      ["Move Up", "Alt+↑", "The block in focus"],
      ["Move Down", "Alt+↓", "The block in focus"],
      ["Undo", "Ctrl+Z"],
      ["Redo", "Ctrl+Shift+Z"],
      ["Bold", "Ctrl+B", "In text"],
      ["Italic", "Ctrl+I", "In text"],
      ["Link", "Ctrl+K", "In text"],
      ["Pen", "P", "In a sketch"],
      ["Eraser", "E", "In a sketch"],
      ["Add Child", "Tab", "In a mind map"],
      ["Add Sibling", "Enter", "In a mind map"],
      ["Move Through the Map", "← | → | ↑ | ↓", "In a mind map"],
      ["Edit Node", "F2", "In a mind map"],
      ["Delete Node", "Del", "In a mind map"],
    ]],
    ["Books", [
      ["Contents", "Ctrl+T"],
      ["Add Bookmark", "Ctrl+D"],
    ]],
  ];
  function shortcutRow([name, accelerator, subtitle]) {
    const keys = accelerator.split(" | ")
      .map((combo) => combo.split("+").map((key) => `<kbd class="keycap">${key}</kbd>`).join('<span class="separator">+</span>'))
      .join('<span class="separator">/</span>');
    return `<div class="row shortcut-row"><div class="title-box"><span class="title">${name}</span>${subtitle ? `<span class="subtitle">${subtitle}</span>` : ""}</div><span class="shortcut-label">${keys}</span></div>`;
  }

  // Searching shows one flat list, as the dialog does.
  function filterShortcuts(text) {
    const query = text.trim().toLowerCase();
    const list = $("shortcuts-list");
    if (!query) {
      $("shortcuts-search").value = "";
      // Four sections and twenty shortcuts, and there are more: the dialog
      // starts with a button for each section.
      list.innerHTML = `<div class="navigation-box">${SHORTCUTS.map(([name], index) => `<button class="button" data-section="${index}">${name}</button>`).join("")}</div>`
        + SHORTCUTS.map(([name, items]) => `<section class="group"><div class="group-header"><div class="labels"><h2 class="group-title">${name}</h2></div></div><div class="boxed-list">${items.map(shortcutRow).join("")}</div></section>`).join("");
      return;
    }
    const found = SHORTCUTS.flatMap(([, items]) => items).filter((item) => item.join(" ").toLowerCase().includes(query));
    list.innerHTML = found.length ? `<div class="boxed-list">${found.map(shortcutRow).join("")}</div>` : noResults();
  }

  // --- Events --------------------------------------------------------------

  // mockup.js closes popovers first; these tell what was open before it did.
  let popoverBefore = null;
  const remember = () => { popoverBefore = document.querySelector(".popover.open"); };
  document.addEventListener("click", remember, true);
  document.addEventListener("keydown", remember, true);

  document.addEventListener("click", (event) => {
    const on = (selector) => event.target.closest(selector);
    all(".combo-row").forEach((row) => row.setAttribute("aria-expanded", "false"));

    if (on("#save-confirm")) save(false);
    if (on("#save-local")) save(true);

    const response = on("[data-response]");
    if (response) { answer(response.dataset.response); return; }

    const command = on("[data-command]");
    if (command) {
      if (command.dataset.command === "preferences") openPreferences();
      if (command.dataset.command === "shortcuts") openDialog("shortcuts");
      if (command.dataset.command === "sync") toast("Everything is in sync");
      if (command.dataset.command === "mock-connected") {
        Object.assign(state, { kept: false, expired: false });
        setInstapaper(state.instapaper === "connected" ? "disconnected" : "connected");
      }
      return;
    }
    if (on("#reading-button")) openPreferences("reading");

    const action = on("[data-action]");
    switch (action && action.dataset.action) {
      case "close-dialog": closeDialog(); return;
      case "pop-subpage": popSubpage(); return;
      case "peek": {
        const row = action.closest(".entry-row");
        peek(row, row.querySelector("input").type === "password");
        return;
      }
      case "apply":
        action.hidden = true;
        if (action.closest("#row-docling-url")) checkDocling();
        return;
      case "remove-font": {
        const row = action.closest("[data-font]");
        row.hidden = true;
        renderFonts();
        toast("Font removed", { action: "Undo", onAction() { row.hidden = false; renderFonts(); } });
        return;
      }
      default:
    }

    const section = on("[data-section]");
    if (section) all(".group", $("shortcuts-list"))[section.dataset.section].scrollIntoView({ block: "start" });

    const tab = on("[data-page]");
    if (tab) showPage(tab.dataset.page);
    if (on("#prefs-search-button")) setSearching(!$("prefs-header").classList.contains("searching"));

    const subpage = on("[data-subpage]");
    if (subpage) pushSubpage(subpage.dataset.subpage);

    if (on("#instapaper-connect")) connectInstapaper();
    if (on("#instapaper-disconnect")) disconnectInstapaper();
    if (on("#instapaper-sync")) playSync($("instapaper-status"));
    if (on("#feeds-connect")) connectFeeds();
    if (on("#feeds-disconnect")) disconnectFeeds();
    if (on("#feeds-sync")) playSync($("feeds-status"));
    if (on("#get-token")) toast("Instapaper’s page opens in your browser");
    if (on("#status-fix")) openPreferences("accounts");
    if (on("#docling-guide")) toast("The guide opens in your browser");
    if (on("#font-installed")) toast("The system’s font chooser opens here");
    if (on("#font-file")) toast("The file chooser opens here");
    if (on("#cache-clear")) {
      $("cache-subtitle").textContent = "Empty";
      $("cache-clear").disabled = true;
      toast("Cache cleared");
    }

    const row = on(".switch-row:not(.insensitive)");
    if (row) {
      const control = row.querySelector(".switch");
      const value = control.getAttribute("aria-checked") !== "true";
      control.setAttribute("aria-checked", String(value));
      if (row.dataset.switch === "sync") { state.sync = value; renderInstapaper(); }
      if (row.dataset.switch === "docling") checkDocling();
    }

    const step = on("[data-spin-step]");
    if (step) stepSpin(step.closest(".spin-row"), Number(step.dataset.spinStep));

    const layout = on("[data-layout]");
    if (layout) setLayout(layout.dataset.layout);

    const background = on("[data-reading-bg]");
    if (background) Mockup.setReadingBackground(background.dataset.readingBg);

    const combo = on("[data-combo]");
    if (combo && popoverBefore !== combos[combo.dataset.combo].popover) openCombo(combo.dataset.combo);
  });

  document.addEventListener("input", (event) => {
    const { id } = event.target;
    if (id === "prefs-search") search(event.target.value);
    if (id === "shortcuts-search") filterShortcuts(event.target.value);
    if (id === "entry-token") {
      if (state.instapaper === "refused") state.instapaper = "disconnected";
      renderInstapaper();
    }
    if (id.startsWith("entry-feeds-")) {
      state.feedsStatus = "idle";
      renderFeeds();
    }
    const row = event.target.closest(".entry-row");
    const apply = row && row.querySelector("[data-action='apply']");
    if (apply) {
      apply.hidden = !validEntry(id);
      row.classList.toggle("error", !validEntry(id));
    }
  });

  document.addEventListener("change", (event) => {
    const row = event.target.closest(".spin-row");
    if (row) stepSpin(row, 0);
    // A bad address shows once the field is left, not at the first letter.
    if (event.target.id === "entry-feeds-url" && event.target.value && !parseAddress(event.target.value)) {
      state.feedsStatus = "badaddress";
      renderFeeds();
    }
  });

  document.addEventListener("keydown", (event) => {
    const ctrl = event.ctrlKey && !event.altKey;
    if (event.key === "Escape" && !popoverBefore) {
      // One layer at a time. mockup.js has closed a popover by now.
      if (!$("alert-host").hidden) answer("cancel");
      else if ($("prefs-header").classList.contains("searching")) setSearching(false);
      else if (state.dialog === "shortcuts" && $("shortcuts-search").value) filterShortcuts("");
      else if (all(".nav-page[id^='subpage-']").some((page) => !page.hidden)) popSubpage();
      else closeDialog();
    } else if (event.key === "Enter" && event.target.id === "save-url") {
      save(false);
    } else if (event.key === "Enter" && event.target.id === "entry-token" && event.target.value) {
      connectInstapaper();
    } else if (event.key === "Enter" && event.target.id === "entry-feeds-password" && !$("feeds-connect").disabled) {
      connectFeeds();
    } else if (event.key === "Enter" && event.target.matches(".entry-row input") && validEntry(event.target.id)) {
      const apply = event.target.closest(".entry-row").querySelector("[data-action='apply']:not([hidden])");
      if (apply) apply.click();
    } else if (ctrl && event.key === ",") {
      event.preventDefault();
      openPreferences();
    } else if (ctrl && event.key === "?") {
      event.preventDefault();
      openDialog("shortcuts");
    } else if (ctrl && event.key === "f" && state.dialog) {
      event.preventDefault();
      if (state.dialog === "preferences") setSearching(true);
      else $("shortcuts-search").focus();
    } else if (ctrl && event.key === "n" && !state.dialog) {
      event.preventDefault();
      Mockup.openPopover("save-popover");
    } else if (event.altKey && event.key === "ArrowLeft" && state.dialog) {
      event.preventDefault();
      popSubpage();
    } else if (["ArrowDown", "ArrowUp"].includes(event.key) && event.target.matches(".combo-popover .menu-item")) {
      event.preventDefault();
      const next = event.key === "ArrowDown" ? event.target.nextElementSibling : event.target.previousElementSibling;
      if (next) next.focus();
    }
  });

  // Each page scrolls on its own; the shade line belongs to the header.
  document.addEventListener("scroll", (event) => {
    if (event.target instanceof Element && event.target.matches(".preferences-page")) syncUndershoot(event.target);
  }, true);

  // --- Start ---------------------------------------------------------------

  filterShortcuts("");
  setLayout(["paged", "two"].includes(params.get("layout")) ? params.get("layout") : "scrolled");
  showDocling(null);
  renderFonts();

  const instapaper = params.get("instapaper");
  state.sync = params.get("sync") !== "off";
  state.kept = instapaper === "kept";
  state.expired = instapaper === "expired";
  if (["connecting", "refused", "offline"].includes(instapaper)) $("entry-token").value = "not-a-real-token";
  setInstapaper(["connecting", "refused", "connected"].includes(instapaper) ? instapaper : "disconnected");

  const feeds = params.get("feeds");
  if (feeds === "miniflux") combos.service.set("Miniflux");
  if (feeds === "freshrss" || feeds === "miniflux") state.feeds = { service: combos.service.value, server: "rss.example.org" };
  renderFeeds();

  if (params.get("engine") === "custom") combos.engine.set("Custom");
  if (params.get("docling")) {
    $("switch-docling").setAttribute("aria-checked", "true");
    showDocling(params.get("docling") === "missing" ? "warning" : "ok");
  }

  // The dialog opens now, before the page has loaded, so the fonts it needs
  // are part of that load and a screenshot has them.
  const dialog = params.get("dialog") || (params.get("popover") ? "none" : "preferences");
  if (dialog === "preferences") openPreferences(params.get("page"));
  if (dialog === "shortcuts") openDialog("shortcuts");
  if (params.get("subpage")) pushSubpage(params.get("subpage"));
  if (["connecting", "refused", "unreachable", "noservice", "badaddress"].includes(feeds)) {
    $("entry-feeds-url").value = { noservice: "https://blog.example.org", badaddress: "not a url" }[feeds] || "https://rss.example.org";
    $("entry-feeds-user").value = "helena";
    $("entry-feeds-password").value = "not-a-real-password";
    if (feeds === "connecting") {
      state.feedsStatus = feeds;
      renderFeeds();
    } else {
      failFeeds(feeds, { sticky: true });
    }
  }
  if (params.get("search") !== null) {
    const input = $(dialog === "shortcuts" ? "shortcuts-search" : "prefs-search");
    if (dialog === "preferences") setSearching(true);
    input.value = params.get("search");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }
  if (instapaper === "refused" || instapaper === "offline") failInstapaper(instapaper, { sticky: true });
  if (params.get("toast") === "disconnected") disconnectInstapaper({ sticky: true });
  if (params.get("alert") === "other-account") {
    state.kept = true;
    $("entry-token").value = "other-account-token";
    setInstapaper("connecting");
    askToReplace();
  }

  // These measure the page, so they wait for it (and for mockup.js, which
  // opens ?popover= at the same moment, just before).
  window.addEventListener("load", () => {
    if (params.get("popover") === "save-popover" && params.get("savemenu") === "open" && !$("save-more").hidden) Mockup.toggleSplitMenu("save-menu", true);
    const page = all(".preferences-page").find((element) => element.offsetParent !== null);
    if (page && params.get("scroll")) {
      page.scrollTop = Number(params.get("scroll")) * (page.scrollHeight - page.clientHeight);
      syncUndershoot(page);
    }
    if (params.get("combo")) openCombo(params.get("combo"));
  });
})();
