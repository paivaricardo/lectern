// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// Lectern design mockups: shared behaviour.
//
// Load it at the end of <body>, before the page's own script (which can
// then use the global `Mockup`). It gives every mockup the same
// conventions, so screenshots are deterministic and the pages behave alike:
//
//   ?theme=light|dark     force a style (default: follow the system)
//   ?accent=<name>        a GNOME accent: blue (default), teal, green,
//                         yellow, orange, red, pink, purple, slate
//   ?tooltip=<id>         show the tooltip of the element with this id
//   ?popover=<id>         open the popover with this id
//   ?controls=all         window buttons as on Ubuntu (Minimize, Maximize,
//                         Close) instead of GNOME's Close alone
//
// and these behaviours:
//
//   - Tooltips: an element with a `title` gets a GTK-style tooltip instead
//     of the browser's. "Name (Shortcut)" shows the shortcut dimmed.
//   - Popovers: a button with data-popover="<id>" opens the .popover with
//     that id under itself, or above when there is no room below; a click
//     outside or Esc closes it, and Esc gives the focus back to the button.
//     Mockup.fitPopover(popover, anchor) places one again after its content
//     changed, or one the page opened by itself; Mockup.openMenuAt(popover,
//     x, y) opens a context menu at the pointer.
//   - Split buttons: a button with data-split-menu="<id>" toggles the
//     .split-menu with that id, inside the same popover. Esc closes it first.
//   - Reading Settings: an empty .reading-popover with data-reading-settings
//     gets the first page of the reader's popover, whose background, size
//     and layout buttons work; the rest is in reader.html. The page hears
//     "mockup:reading" on document when the text changed size, and
//     Mockup.setReadingBackground(name) chooses a background.
//   - Style switcher: buttons with data-style="system|light|dark" inside a
//     .style-switcher set the theme.
//   - Toasts: Mockup.toast(title, { action, onAction }). The close button
//     uses #i-window-close, of icons.js.
//   - Shell (base.css section 22): Mockup.shell.toggleSidebar(),
//     .showItems(bool), .showContent(bool), .back(); F9 toggles the sidebar
//     (when narrow, the sections page); a click on the dimming closes the
//     overlay; the sidebar button reflects the state; when narrow, every
//     .shell .sidebar gets .page (AdwSidebar's mode=page).
//   - Toolbar views: the top bar gets its shade line while the content is
//     scrolled.
//
// Page code reaches all of it through the global `Mockup`.

(function () {
  "use strict";

  const params = new URLSearchParams(window.location.search);
  const root = document.documentElement;

  // --- Theme and accent ----------------------------------------------------

  const ACCENTS = ["blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate"];

  function setTheme(theme) {
    if (theme === "light" || theme === "dark") {
      root.dataset.theme = theme;
    } else {
      delete root.dataset.theme;
    }
    const current = root.dataset.theme || "system";
    document.querySelectorAll(".style-switcher [data-style]").forEach((button) => {
      button.setAttribute("aria-checked", String(button.dataset.style === current));
    });
  }

  function setAccent(name) {
    if (ACCENTS.includes(name)) {
      root.style.setProperty("--accent-bg-color", `var(--accent-${name})`);
    }
  }

  // --- Tooltips ------------------------------------------------------------

  let tooltip = null;
  let tooltipTarget = null;
  let tooltipTimer = 0;

  function tooltipText(element) {
    return element.dataset.tooltip || element.getAttribute("title") || "";
  }

  // Move the title aside while the pointer is over the element, so the
  // browser does not draw its own tooltip as well.
  function stashTitle(element) {
    if (element.hasAttribute("title")) {
      element.dataset.tooltip = element.getAttribute("title");
      element.removeAttribute("title");
    }
  }

  function restoreTitle(element) {
    if (element.dataset.tooltip) {
      element.setAttribute("title", element.dataset.tooltip);
      delete element.dataset.tooltip;
    }
  }

  function showTooltip(element) {
    const text = tooltipText(element);
    if (!text) return;
    if (!tooltip) {
      tooltip = document.createElement("div");
      tooltip.className = "tooltip";
      tooltip.setAttribute("role", "tooltip");
      document.body.append(tooltip);
    }
    const match = text.match(/^(.*) \(([^()]+)\)$/);
    tooltip.textContent = match ? match[1] : text;
    if (match) {
      const accel = document.createElement("span");
      accel.className = "accel";
      accel.textContent = match[2];
      tooltip.append(accel);
    }
    tooltip.style.display = "block";
    const rect = element.getBoundingClientRect();
    const tip = tooltip.getBoundingClientRect();
    let left = rect.left + rect.width / 2 - tip.width / 2;
    left = Math.max(6, Math.min(left, window.innerWidth - tip.width - 6));
    let top = rect.bottom + 6;
    if (top + tip.height > window.innerHeight - 6) top = rect.top - tip.height - 6;
    tooltip.style.left = `${Math.round(left)}px`;
    tooltip.style.top = `${Math.round(top)}px`;
    tooltipTarget = element;
  }

  function hideTooltip() {
    window.clearTimeout(tooltipTimer);
    if (tooltip) tooltip.style.display = "none";
    if (tooltipTarget) restoreTitle(tooltipTarget);
    tooltipTarget = null;
  }

  document.addEventListener("pointerover", (event) => {
    const element = event.target.closest("[title], [data-tooltip]");
    if (!element || element === tooltipTarget) return;
    hideTooltip();
    stashTitle(element);
    tooltipTarget = element;
    tooltipTimer = window.setTimeout(() => showTooltip(element), 450);
  });

  document.addEventListener("pointerout", (event) => {
    if (tooltipTarget && !tooltipTarget.contains(event.relatedTarget)) hideTooltip();
  });

  document.addEventListener("pointerdown", hideTooltip);

  document.addEventListener("focusin", (event) => {
    const element = event.target.closest("[title], [data-tooltip]");
    if (!element || !element.matches(":focus-visible")) return;
    hideTooltip();
    stashTitle(element);
    showTooltip(element);
  });

  document.addEventListener("focusout", hideTooltip);

  // --- Popovers ------------------------------------------------------------

  let openPopoverButton = null;

  function closePopovers() {
    document.querySelectorAll(".popover.open").forEach((popover) => popover.classList.remove("open"));
    if (openPopoverButton) openPopoverButton.setAttribute("aria-expanded", "false");
    openPopoverButton = null;
    document.querySelectorAll("[data-split-menu]").forEach((arrow) => arrow.setAttribute("aria-expanded", "false"));
  }

  // Under the anchor, centered on it and inside the window; above it when
  // there is no room below and there is above, as GTK does. One that is taller
  // than both takes the larger room and scrolls.
  function fitPopover(popover, anchor) {
    popover.classList.remove("cropped");
    popover.style.maxHeight = "";
    const bounds = (document.querySelector(".window") || document.body).getBoundingClientRect();
    const origin = (popover.offsetParent || document.body).getBoundingClientRect();
    const rect = anchor.getBoundingClientRect();
    const width = popover.offsetWidth;
    const height = popover.offsetHeight;
    const center = rect.left + rect.width / 2;
    const left = Math.max(bounds.left + 6, Math.min(center - width / 2, bounds.right - width - 6));
    const below = rect.bottom + 10;
    const roomBelow = bounds.bottom - 6 - below;
    const roomAbove = rect.top - 10 - (bounds.top + 6);
    const up = height > roomBelow && (height <= roomAbove || roomAbove > roomBelow);
    const room = Math.floor(up ? roomAbove : roomBelow);
    if (height > room) {
      popover.classList.add("cropped");
      popover.style.maxHeight = `${room}px`;
    }
    const above = rect.top - 10 - Math.min(height, room);
    popover.classList.toggle("above", up);
    popover.style.left = `${Math.round(left - origin.left)}px`;
    popover.style.top = `${Math.round((up ? above : below) - origin.top)}px`;
    popover.style.setProperty("--arrow-x", `${Math.round(center - left)}px`);
  }

  // A context menu, with its corner at the pointer and inside the window.
  function openMenuAt(popover, x, y) {
    closePopovers();
    hideTooltip();
    popover.classList.add("open");
    const area = (popover.offsetParent || document.body).getBoundingClientRect();
    popover.style.left = `${Math.round(Math.max(6, Math.min(x - area.left, area.width - popover.offsetWidth - 6)))}px`;
    popover.style.top = `${Math.round(Math.max(6, Math.min(y - area.top, area.height - popover.offsetHeight - 6)))}px`;
  }

  // The menu of an AdwSplitButton, under its arrow.
  function toggleSplitMenu(id, open) {
    const menu = document.getElementById(id);
    const arrow = document.querySelector(`[data-split-menu="${id}"]`);
    const shown = open === undefined ? !menu.classList.contains("open") : open;
    menu.classList.toggle("open", shown);
    arrow.setAttribute("aria-expanded", String(shown));
    if (shown) fitPopover(menu, arrow);
  }

  function openPopover(id, button) {
    const popover = document.getElementById(id);
    if (!popover) return;
    button = button || document.querySelector(`[data-popover="${id}"]`);
    if (!button || button.offsetParent === null) {
      button = [...document.querySelectorAll(`[data-popover="${id}"]`)].find((b) => b.offsetParent !== null);
    }
    if (!button) return;
    closePopovers();
    hideTooltip();
    // A button of a pane that scrolls comes into sight first.
    const pane = button.closest(".scroll");
    if (pane) {
      const view = pane.getBoundingClientRect();
      const rect = button.getBoundingClientRect();
      pane.scrollTop += Math.max(0, rect.bottom + 6 - view.bottom) - Math.max(0, view.top - rect.top + 6);
    }
    popover.classList.add("open");
    fitPopover(popover, button);
    button.setAttribute("aria-expanded", "true");
    openPopoverButton = button;
    const focusable = popover.querySelector("input, [autofocus]");
    if (focusable) focusable.focus({ preventScroll: true });
  }

  document.addEventListener("click", (event) => {
    const split = event.target.closest("[data-split-menu]");
    if (split) {
      toggleSplitMenu(split.dataset.splitMenu);
      return;
    }
    const splitMenu = document.querySelector(".split-menu.open");
    if (splitMenu && !splitMenu.contains(event.target)) toggleSplitMenu(splitMenu.id, false);
    const trigger = event.target.closest("[data-popover]");
    if (trigger) {
      event.preventDefault();
      if (trigger === openPopoverButton) {
        closePopovers();
      } else {
        openPopover(trigger.dataset.popover, trigger);
      }
      return;
    }
    const style = event.target.closest(".style-switcher [data-style]");
    if (style) {
      setTheme(style.dataset.style);
      return;
    }
    if (event.target.closest(".popover .menu-item:not([data-keep-open])")) {
      closePopovers();
      return;
    }
    if (!event.target.closest(".popover")) closePopovers();
  });

  // --- Toasts --------------------------------------------------------------

  let toastTimer = 0;

  function toast(title, options = {}) {
    let overlay = document.querySelector(".toast-overlay");
    if (!overlay) {
      overlay = document.createElement("div");
      overlay.className = "toast-overlay";
      (document.querySelector(".window") || document.body).append(overlay);
    }
    overlay.replaceChildren();
    const element = document.createElement("div");
    element.className = "toast";
    element.setAttribute("role", "status");
    const label = document.createElement("span");
    label.className = "toast-title";
    label.textContent = title;
    element.append(label);
    if (options.action) {
      const action = document.createElement("button");
      action.className = "button toast-action";
      action.textContent = options.action;
      action.addEventListener("click", () => {
        overlay.replaceChildren();
        if (options.onAction) options.onAction();
      });
      element.append(action);
    }
    const close = document.createElement("button");
    close.className = "button image toast-close";
    close.setAttribute("title", "Dismiss");
    close.setAttribute("aria-label", "Dismiss");
    close.innerHTML = '<svg class="icon" aria-hidden="true"><use href="#i-window-close"/></svg>';
    close.addEventListener("click", () => overlay.replaceChildren());
    element.append(close);
    overlay.append(element);
    window.clearTimeout(toastTimer);
    if (!options.sticky) toastTimer = window.setTimeout(() => overlay.replaceChildren(), 5000);
  }

  // --- Shell ---------------------------------------------------------------

  const medium = window.matchMedia("(width <= 1180px)");
  const narrow = window.matchMedia("(width <= 860px)");

  function shellElement() {
    return document.querySelector(".shell");
  }

  function sidebarVisible() {
    const shell = shellElement();
    if (!shell) return false;
    if (narrow.matches) return !shell.classList.contains("show-items");
    return medium.matches ? shell.classList.contains("sidebar-open") : !shell.classList.contains("sidebar-hidden");
  }

  function syncSidebarButtons() {
    const shown = sidebarVisible();
    document.querySelectorAll("[data-action='toggle-sidebar']").forEach((button) => {
      button.setAttribute("aria-pressed", String(shown));
    });
  }

  function setSidebar(shown) {
    const shell = shellElement();
    if (!shell) return;
    if (narrow.matches) {
      // The sections are a page: showing them goes back from the items.
      shell.classList.toggle("show-items", !shown);
    } else if (medium.matches) {
      shell.classList.toggle("sidebar-open", shown);
    } else {
      shell.classList.toggle("sidebar-hidden", !shown);
    }
    syncSidebarButtons();
  }

  function toggleSidebar() {
    setSidebar(!sidebarVisible());
  }

  // Narrow only: the items page (list and reader) over the sections page.
  function showItems(shown) {
    const shell = shellElement();
    if (shell) shell.classList.toggle("show-items", shown);
  }

  // Narrow only: the reader page over the list page.
  function showContent(shown) {
    const shell = shellElement();
    if (!shell) return;
    shell.classList.toggle("show-content", shown);
    if (shown) shell.classList.add("show-items");
  }

  // The back button and Alt+Left: one page back, when narrow.
  function back() {
    const shell = shellElement();
    if (!shell || !narrow.matches) return;
    if (shell.classList.contains("show-content")) {
      showContent(false);
    } else {
      showItems(false);
    }
  }

  // AdwSidebar's mode follows the narrow breakpoint, as a setter would.
  function syncSidebarMode() {
    document.querySelectorAll(".shell .sidebar").forEach((sidebar) => {
      sidebar.classList.toggle("page", narrow.matches);
    });
  }

  medium.addEventListener("change", () => {
    const shell = shellElement();
    if (shell) shell.classList.remove("sidebar-open");
    syncSidebarButtons();
  });

  narrow.addEventListener("change", () => {
    const shell = shellElement();
    if (shell) shell.classList.remove("sidebar-open");
    syncSidebarMode();
    syncSidebarButtons();
  });

  document.addEventListener("click", (event) => {
    if (event.target.closest("[data-action='toggle-sidebar']")) toggleSidebar();
    if (event.target.closest(".shell-dimming")) setSidebar(false);
  });

  // --- Window controls -----------------------------------------------------

  function windowButton(kind, label) {
    const button = document.createElement("button");
    button.className = "window-button";
    button.dataset.window = kind;
    button.setAttribute("title", label);
    button.setAttribute("aria-label", label);
    button.innerHTML = `<svg class="icon" aria-hidden="true"><use href="#i-window-${kind}"/></svg>`;
    return button;
  }

  // Ubuntu's decoration layout: Minimize, Maximize, Close at the end.
  function addWindowButtons() {
    document.querySelectorAll(".window-controls").forEach((controls) => {
      if (controls.querySelector("[data-window='minimize']")) return;
      controls.prepend(windowButton("minimize", "Minimize"), windowButton("maximize", "Maximize"));
    });
  }

  // --- Reading Settings ----------------------------------------------------

  // The first page of the reader's popover, for the mockups that show a
  // reader but are not about it. reader.html has the whole popover, and the
  // reader spec owns it; the sizes are the spec's.
  const READING_SIZES = [70, 80, 90, 100, 110, 120, 135, 150, 175, 200];
  const READING_BACKGROUNDS = ["System", "Light", "Sepia", "Dark", "Black"];
  const READING_LAYOUTS = [
    ["scrolled", "Scrolled", "i-view-continuous"],
    ["paged", "Paged", "i-view-paged"],
    ["two", "Two Columns", "i-view-dual"],
  ];
  let readingSize = 100;

  function readingSettingsHtml() {
    const use = (id, extra = "") => `<svg class="icon${extra}" aria-hidden="true"><use href="#${id}"/></svg>`;
    const nav = (name, value, preview) =>
      `<button class="settings-nav" data-reading-more="${name}"><span class="label">${name}</span><span class="value${preview ? " font-preview" : ""}"${preview ? ' style="font-family: var(--font-literata)"' : ""}>${value}</span>${use("i-go-next")}</button>`;
    return `<div class="popover-pages"><section class="popover-page active">
      <div class="bg-swatches" role="radiogroup" aria-label="Background">${READING_BACKGROUNDS.map((name, i) => {
        const id = name.toLowerCase();
        return `<button role="radio" data-reading-bg="${id}" aria-checked="${i === 0}" title="${name} Background" aria-label="${name} Background"><span class="bg-swatch ${id}">${i ? "Aa" : ""}${use("i-object-select", " badge")}</span><span class="name">${name}</span></button>`;
      }).join("")}</div>
      <div class="linked size-row" role="group" aria-label="Text Size">
        <button class="button smaller" data-reading-size="-1" title="Smaller Text (Ctrl+−)" aria-label="Smaller Text">A</button>
        <button class="button numeric" data-reading-size="0" title="Reset Text Size (Ctrl+0)" aria-label="Reset Text Size">100%</button>
        <button class="button larger" data-reading-size="1" title="Larger Text (Ctrl+=)" aria-label="Larger Text">A</button>
      </div>
      <div class="settings-group">${nav("Font", "Literata", true)}</div>
      <div class="toggle-group layout-toggle" role="radiogroup" aria-label="Page Layout">${READING_LAYOUTS.map(([id, name, icon]) => `<button role="radio" data-reading-layout="${id}" aria-pressed="${id === "scrolled"}" title="${name}" aria-label="${name}">${use(icon)}<span>${name}</span></button>`).join("")}</div>
      <div class="settings-group">${nav("Text Layout", "")}${nav("Advanced", "")}</div>
      <div class="menu-separator"></div>
      <div class="menu">
        <button class="menu-item" role="menuitem" data-reading-more="Fullscreen"><span class="label">Fullscreen</span><span class="accel">F11</span></button>
        <button class="menu-item" role="menuitem" data-reading-more="Zen Mode"><span class="label">Zen Mode</span><span class="accel">Z</span></button>
      </div>
    </section></div>`;
  }

  function setReadingBackground(name) {
    const pane = document.querySelector(".reader-pane");
    if (pane) pane.dataset.bg = name;
    document.querySelectorAll("[data-reading-bg]").forEach((b) => b.setAttribute("aria-checked", String(b.dataset.readingBg === name)));
  }

  function setReadingSize(direction) {
    const index = READING_SIZES.indexOf(readingSize) + direction;
    readingSize = direction === 0 ? 100 : READING_SIZES[Math.max(0, Math.min(READING_SIZES.length - 1, index))];
    document.querySelector(".window").style.setProperty("--reader-font-size", `${(18 * readingSize) / 100}px`);
    document.querySelector("[data-reading-size='0']").textContent = `${readingSize}%`;
    document.dispatchEvent(new CustomEvent("mockup:reading"));
  }

  document.querySelectorAll("[data-reading-settings]").forEach((popover) => {
    popover.innerHTML = readingSettingsHtml();
    popover.addEventListener("click", (event) => {
      const button = event.target.closest("button");
      if (!button) return;
      const data = button.dataset;
      if (data.readingBg) setReadingBackground(data.readingBg);
      if (data.readingSize) setReadingSize(Number(data.readingSize));
      if (data.readingLayout) {
        popover.querySelectorAll("[data-reading-layout]").forEach((b) => b.setAttribute("aria-pressed", String(b === button)));
        if (data.readingLayout !== "scrolled") toast("The reader mockup shows this layout");
      }
      if (data.readingMore) toast(`The reader mockup has ${data.readingMore}`);
    });
  });

  // --- Keyboard ------------------------------------------------------------

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      const splitMenu = document.querySelector(".split-menu.open");
      if (splitMenu) {
        toggleSplitMenu(splitMenu.id, false);
        document.querySelector(`[data-split-menu="${splitMenu.id}"]`).focus({ preventScroll: true });
      } else if (document.querySelector(".popover.open")) {
        const button = openPopoverButton;
        const focused = document.activeElement;
        closePopovers();
        if (button && (!focused || focused === document.body || focused.closest(".popover"))) button.focus({ preventScroll: true });
      } else if (medium.matches && !narrow.matches && sidebarVisible()) {
        setSidebar(false);
      }
    }
    if (event.key === "F9") {
      event.preventDefault();
      toggleSidebar();
    }
  });

  // --- Toolbar views: the shade line while scrolled ------------------------

  document.addEventListener(
    "scroll",
    (event) => {
      const content = event.target;
      if (!(content instanceof Element) || !content.matches(".toolbar-content")) return;
      const view = content.closest(".toolbar-view");
      if (view) view.classList.toggle("undershoot-top", content.scrollTop > 0);
    },
    true,
  );

  // --- Start ---------------------------------------------------------------

  setTheme(params.get("theme"));
  setAccent(params.get("accent"));

  window.Mockup = {
    params,
    setTheme,
    setAccent,
    toast,
    openPopover,
    fitPopover,
    openMenuAt,
    toggleSplitMenu,
    closePopovers,
    setReadingBackground,
    showTooltip(id) {
      const element = document.getElementById(id);
      if (element) {
        stashTitle(element);
        showTooltip(element);
      }
    },
    media: { medium, narrow },
    shell: { toggleSidebar, setSidebar, showItems, showContent, back, syncSidebarButtons, syncSidebarMode, sidebarVisible },
  };

  if (params.get("controls") === "all") addWindowButtons();
  syncSidebarMode();

  // Page scripts run their own setup first (they may build the buttons),
  // then the URL can open a popover or a tooltip.
  window.addEventListener("load", () => {
    syncSidebarButtons();
    setTheme(root.dataset.theme || "system");
    if (params.get("popover")) openPopover(params.get("popover"));
    if (params.get("tooltip")) window.Mockup.showTooltip(params.get("tooltip"));
  });
})();
