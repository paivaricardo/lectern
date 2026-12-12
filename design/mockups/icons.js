// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// Lectern design mockups: the symbolic icons.
//
// One drawing per icon of design/spec/icons.md, under the icon's own name
// without "-symbolic", for every mockup. Load it first in <body>:
//
//   <script src="icons.js"></script>
//   <svg class="icon" aria-hidden="true"><use href="#i-edit-find"/></svg>
//
// They are drawn on the 16 px grid, in white: 2 px strokes with round ends, and
// only what differs is said here. Each one is a mask, filled once with
// currentColor, as GTK colors a symbolic icon: where two shapes overlap, a
// translucent color does not get darker.
//
// These are the mockups' drawings, not the files the app ships: icons.html
// shows them all, and the list says where the app takes each one from.

(function () {
  "use strict";

  // Drawn for Lectern, since neither Adwaita nor the Icon Library has them.
  const NEW = {
    "cloud-disabled": '<g mask="url(#i-cut)"><path d="M7.5 3C5.19 3 3.26 4.75 3.02 7.05C1.85 7.27 1 8.3 1 9.5C1 10.88 2.12 12 3.5 12C4.12 12 11.26 12 12 12C13.66 12 15 10.66 15 9C15 7.34 13.66 6 12 6Q11.87 6 11.75 6.01C11.11 4.21 9.41 3 7.5 3Z"/></g><path d="M2 2l12 12"/>',
    "topic": '<path d="M6.75 3l-1.5 10M10.75 3l-1.5 10M3.25 6h10.5M2.25 10h10.5"/>',
    "mind-map": '<g fill="currentColor" stroke="none"><rect x="1" y="5.5" width="5" height="5" rx="1.5"/><rect x="10" y="1" width="5" height="4" rx="1.25"/><rect x="10" y="11" width="5" height="4" rx="1.25"/></g><path d="M5 8h3M10.5 3H10a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2h.5"/>',
    "mind-map-add-child": '<rect fill="currentColor" stroke="none" x="1" y="1" width="7" height="5" rx="1.5"/><path d="M4 6v3a2 2 0 0 0 2 2M12 8v6M9 11h6"/>',
    "mind-map-add-sibling": '<rect fill="currentColor" stroke="none" x="6" y="1" width="9" height="5" rx="1.5"/><path d="M6 3.5H4a2 2 0 0 0-2 2V10a2 2 0 0 0 2 2M11 9v6M8 12h6"/>',
    "highlighter": '<path d="M11.2 2l2.8 2.8-5.4 5.4-2.8-2.8z"/><path fill="currentColor" stroke="none" d="M5 6.8l4.2 4.2-1.7 1.4-4.5.6.6-4.5z"/><path d="M2 15h8"/>',
  };

  // The Icon Library's own (the Icon Development Kit, CC0-1.0).
  const KIT = {
    "book": '<path d="M4 11L13 11C13.55 11 14 11.45 14 12L14 14C14 14.55 13.55 15 13 15L4 15C2.9 15 2 14.1 2 13C2 11.9 2.9 11 4 11ZM4 1L13 1C13.55 1 14 1.45 14 2L14 14C14 14.55 13.55 15 13 15L4 15C2.9 15 2 14.1 2 13L2 3C2 1.9 2.9 1 4 1Z"/>',
    "box": '<path d="M14 5L14 13.38C14 14.28 13.28 15 12.38 15L3.62 15C2.72 15 2 14.28 2 13.38L2 5ZM1.97 1L14.03 1C14.57 1 15 1.43 15 1.97L15 5L1 5L1 1.97C1 1.43 1.43 1 1.97 1Z"/><rect stroke-width="1" x="5" y="7.5" width="6" height="2" rx="1" ry="1"/>',
    "brush": '<path d="M14 2L8.68 7.32"/><path stroke-linecap="butt" stroke-linejoin="miter" d="M10 10.5C10 12.99 7.99 15 5.5 15L1 15L1 10.5C1 8.01 3.01 6 5.5 6C7.99 6 10 8.01 10 10.5Z"/>',
    "catlog": '<path d="M4 6L1 6L1 13C1 14.1 1.9 15 3 15L13 15C14.1 15 15 14.1 15 13L15 6L12 6M12 1L8 5L8 14L12 10L12 1M4 1L8 5L8 14L4 10L4 1"/>',
    "clock-plus": '<path d="M8 15C4.13 15 1 11.87 1 8C1 4.13 4.13 1 8 1C11.87 1 15 4.13 15 8"/><path d="M9 12L15 12M12 9L12 15"/><path stroke-width=".75" d="M8.5 8.5C8.5 8.78 8.28 9 8 9C7.72 9 7.5 8.78 7.5 8.5C7.5 8.22 7.72 8 8 8C8.28 8 8.5 8.22 8.5 8.5ZM6 6.51L7.65 8.15M8.35 8.16L11.53 5"/>',
    "compass": '<circle stroke-linecap="butt" cx="8" cy="8" r="7"/><path stroke-width="1" stroke-linejoin="miter" d="M9.98 3.23C9.74 3.21 9.5 3.28 9.3 3.43L5.47 5.83C5 6.13 4.73 6.66 4.76 7.22L5.04 11.76C5.03 12.62 6.01 13.11 6.7 12.6L10.46 10.19C10.94 9.89 11.21 9.36 11.18 8.8L10.96 4.27C10.96 3.72 10.53 3.26 9.98 3.23ZM8 7C8.55 7 9 7.45 9 8C9 8.55 8.55 9 8 9C7.45 9 7 8.55 7 8C7 7.45 7.45 7 8 7Z"/>',
    "draw": '<path d="M4 11.18L4 13.29C4 14.24 4.76 15 5.71 15L10.29 15C11.24 15 12 14.24 12 13.29L12 11.17M13.21 8.96L12.79 10.04C12.31 11.22 11.16 12 9.88 12L6.12 12C4.84 12 3.69 11.22 3.21 10.04L2.79 8.96C2.3 7.76 2.53 6.38 3.38 5.39L6.62 1.61C6.97 1.2 7.47.97 8 .97C8.53.97 9.03 1.2 9.38 1.61L12.62 5.39C13.47 6.38 13.7 7.76 13.21 8.96Z"/><path stroke-width="1" d="M8 5.49L8 1M9.51 7.01C9.51 7.84 8.84 8.52 8 8.52C7.16 8.52 6.49 7.84 6.49 7.01C6.49 6.17 7.16 5.49 8 5.49C8.84 5.49 9.51 6.17 9.51 7.01Z"/>',
    "eraser": '<path d="M10.02 14.63L14.35 10.52C14.65 10.23 14.83 9.84 14.83 9.43C14.83 9.01 14.67 8.61 14.38 8.32L9.7 3.67C9.08 3.05 8.08 3.05 7.46 3.67L1.6 9.48C1.3 9.77 1.14 10.17 1.14 10.59C1.14 11 1.31 11.4 1.61 11.68L4.69 14.63C4.94 14.87 5.27 15 5.61 15L9.09 15C9.44 15 9.77 14.87 10.02 14.63Z"/><path stroke-width="1" d="M4.65 6.48L11.36 13.36"/>',
    "globe-equator": '<path d="M1 8L15 8M11 7.99C11 11.86 9.66 15 8 15C6.35 15 5.01 11.86 5.01 7.99C5.01 4.12 6.35.98 8 .98C9.66.98 11 4.12 11 7.99ZM15 8C15 11.87 11.87 15 8 15C4.13 15 1 11.87 1 8C1 4.13 4.13 1 8 1C11.87 1 15 4.13 15 8Z"/>',
    "inbox": '<path d="M1 9L1.75 2.97A2.25 2.25 138.56 0 1 3.99 1L12.01 1A2.25 2.25 41.44 0 1 14.25 2.97L15 9M1 9L1 13A2 2 0 0 0 3 15L13 15A2 2 0 0 0 15 13L15 9L11 9L10 11L6 11L5 9Z"/>',
    "library": '<path d="M1 15L1 2L3 2L3 15Z"/><path stroke-linejoin="miter" d="M6 15L6 5"/><path stroke-linejoin="miter" d="M9 3L9 15"/><path d="M10.91 1.47L14.5 14.62"/>',
    "note": '<path d="M10.69 1L5.31 1C2.93 1 1 2.93 1 5.31L1 10.69C1 13.07 2.93 15 5.31 15L10.69 15C13.07 15 15 13.07 15 10.69L15 5.31C15 3.23 12.92 1 10.69 1Z"/><path stroke-width="1" d="M4.49 4.5L8.53 4.5M4.49 11.5L6.53 11.5M4.49 9.5L11.53 9.5M4.49 7.5L11.53 7.5"/>',
    "quotation": '<path d="M7 1L5 4L5 5C5 5.55 5.45 6 6 6C6.55 6 7 5.55 7 5C7 4.45 6.55 4 6 4L5 4M3 1L1 4L1 5C1 5.55 1.45 6 2 6C2.55 6 3 5.55 3 5C3 4.45 2.55 4 2 4L1 4"/><path d="M9 15L11 12L11 11C11 10.45 10.55 10 10 10C9.45 10 9 10.45 9 11C9 11.55 9.45 12 10 12L11 12M13 15L15 12L15 11C15 10.45 14.55 10 14 10C13.45 10 13 10.45 13 11C13 11.55 13.45 12 14 12L15 12"/>',
    "sliders": '<path d="M8 13L1 13M12 13L15 13M7 8L15 8M3 8L1 8M13 3L15 3M9 3L1 3M12 13C12 14.1 11.1 15 10 15C8.9 15 8 14.1 8 13C8 11.9 8.9 11 10 11C11.1 11 12 11.9 12 13ZM7 8C7 9.1 6.1 10 5 10C3.9 10 3 9.1 3 8C3 6.9 3.9 6 5 6C6.1 6 7 6.9 7 8ZM13 3C13 4.1 12.1 5 11 5C9.9 5 9 4.1 9 3C9 1.9 9.9 1 11 1C12.1 1 13 1.9 13 3Z"/>',
    "star": '<path d="M4.56 9.17L1.39 6.92C1.09 6.7.95 6.31 1.07 5.95C1.18 5.59 1.52 5.35 1.89 5.35L5.9 5.37L7.15 1.63C7.27 1.26 7.62 1.01 8 1.01C8.39 1.01 8.73 1.26 8.85 1.63L10.05 5.32L14.11 5.33C14.49 5.34 14.82 5.58 14.94 5.94C15.05 6.3 14.92 6.7 14.61 6.92L11.44 9.17L12.74 12.78C12.87 13.15 12.76 13.56 12.45 13.81C12.14 14.05 11.72 14.07 11.39 13.86L8.04 11.67L4.69 13.86C4.36 14.07 3.92 14.05 3.61 13.81C3.3 13.57 3.18 13.15 3.31 12.77Z"/>',
    "tag": '<path stroke-linecap="butt" d="M1 7L1 4C1 2.34 2.34 1 4 1L7 1C7.64 1 8.25 1.25 8.71 1.71L14 7C14.55 7.55 14.55 8.45 14 9L9 14C8.45 14.55 7.55 14.55 7 14L1.71 8.71C1.25 8.25 1 7.64 1 7Z"/><path stroke-width="3" d="M4.5 4.5L4.5 4.5"/>',
  };

  // Adwaita's and libadwaita's, by the Icon Library's drawing of the same icon.
  const TWINS = {
    "adw-avatar-default": '<path d="M15 15A4 4 45 0 0 11 11L5 11A4 4 135 0 0 1 15M12 5C12 7.21 10.21 9 8 9C5.79 9 4 7.21 4 5C4 2.79 5.79 1 8 1C10.21 1 12 2.79 12 5Z"/>',
    "adw-entry-apply": '<path d="M3 9L6 12L13 4"/>',
    "adw-entry-edit": '<path d="M2 13L3 14M2 11L5 14M10 3L13 6M2 14L2 11L10.46 2.54C11.31 1.69 12.69 1.69 13.54 2.54C14.35 3.39 14.31 4.74 13.46 5.54L5 14Z"/>',
    "adw-expander-arrow": '<path d="M3 10L8 5L13 10"/>',
    "adw-external-link": '<path d="M10 1L15 1L15 6M8 8L15 1M7 3L3 3C1.9 3 1 3.9 1 5L1 13C1 14.1 1.9 15 3 15L11 15C12.1 15 13 14.1 13 13L13 9"/>',
    "application-rss+xml": '<path d="M3 12C3 12.55 3.45 13 4 13C4.55 13 5 12.55 5 12C5 11.45 4.55 11 4 11C3.45 11 3 11.45 3 12ZM9 13C9 9.69 6.31 7 3 7M3 3C8.52 3 13 7.48 13 13"/>',
    "audio-volume-muted": '<path d="M10 10L14 6M10 6L14 10"/><path fill="currentColor" d="M6 3L6 13L3 10L1 10L1 6L3 6Z"/>',
    "bookmark-new": '<path d="M6 11L2 13L2 3C2 1.9 2.9 1 4 1L8 1C9.1 1 10 1.9 10 3L10 6M9 12L15 12M12 9L12 15"/>',
    "edit-copy": '<path d="M3 10C1.9 10 1 9.1 1 8L1 3C1 1.9 1.9 1 3 1L8 1C9.1 1 10 1.9 10 3M6 8L6 13C6 14.1 6.9 15 8 15L13 15C14.1 15 15 14.1 15 13L15 8C15 6.9 14.1 6 13 6L8 6C6.9 6 6 6.9 6 8Z"/>',
    "edit-find": '<path d="M14 14L10.39 10.39M12 6.51C11.99 9.55 9.52 12.01 6.49 12C3.45 11.99.99 9.52 1 6.49C1.01 3.45 3.48.99 6.51 1C9.55 1.01 12.01 3.48 12 6.51Z"/>',
    "edit-redo": '<path d="M11 3L15 7L11 11M15 7L4 7C2.34 7 1 8.34 1 10C1 11.66 2.34 13 4 13"/>',
    "edit-undo": '<path d="M5 3L1 7L5 11M1 7L12 7C13.66 7 15 8.34 15 10C15 11.66 13.66 13 12 13"/>',
    "folder": '<path d="M1 4L1 12C1 13.1 1.9 14 3 14L13 14C14.1 14 15 13.1 15 12L15 6C15 4.9 14.1 4 13 4L9.56 4C9.2 4 8.86 3.86 8.61 3.6L7.39 2.4C7.14 2.14 6.8 2 6.44 2L3 2C1.9 2 1 2.9 1 4Z"/><path stroke-width="1" d="M1 4.5L9.49 4.5C9.77 4.5 10 4.27 10 4"/>',
    "go-down": '<path d="M2 5L8 11L14 5"/>',
    "go-next": '<path d="M5 2L11 8L5 14"/>',
    "go-previous": '<path d="M11 2L5 8L11 14"/>',
    "go-up": '<path d="M2 11L8 5L14 11"/>',
    "mail-send-receive": '<path d="M14 4L11 1L8 4M11 11L11 1"/><path d="M2 12L5 15L8 12M5 5L5 15"/>',
    "object-select": '<path d="M3 9L6 12L13 4"/>',
    "open-menu": '<path d="M2 13L14 13M2 8L14 8M2 3L14 3"/>',
    "sidebar-show": '<path d="M15 4L15 12C15 13.1 14.1 14 13 14L3 14C1.9 14 1 13.1 1 12L1 4C1 2.9 1.9 2 3 2L13 2C14.1 2 15 2.9 15 4Z"/><path fill="currentColor" stroke="none" fill-opacity=".35" d="M6.5 2L6.5 14L3 14C1.9 14 1 13.1 1 12L1 4C1 2.9 1.9 2 3 2Z"/><path stroke-width="1" stroke-linecap="butt" d="M6.5 2L6.5 14"/>',
    "sidebar-show-right": '<path d="M1 4L1 12C1 13.1 1.9 14 3 14L13 14C14.1 14 15 13.1 15 12L15 4C15 2.9 14.1 2 13 2L3 2C1.9 2 1 2.9 1 4Z"/><path fill="currentColor" stroke="none" fill-opacity=".35" d="M9.5 2L9.5 14L13 14C14.1 14 15 13.1 15 12L15 4C15 2.9 14.1 2 13 2Z"/><path stroke-width="1" stroke-linecap="butt" d="M9.5 2L9.5 14"/>',
    "system-search": '<path d="M14 14L10.39 10.39M12 6.51C11.99 9.55 9.52 12.01 6.49 12C3.45 11.99.99 9.52 1 6.49C1.01 3.45 3.48.99 6.51 1C9.55 1.01 12.01 3.48 12 6.51Z"/>',
    "user-bookmarks": '<path d="M3 3L3 14L8 12L13 14L13 3C13 1.9 12.1 1 11 1L5 1C3.9 1 3 1.9 3 3Z"/>',
    "user-trash": '<path d="M3 4L3 13C3 14.1 3.9 15 5 15L11 15C12.1 15 13 14.1 13 13L13 4"/><path d="M15 4L1 4"/><path d="M5 4L5 3C5 1.9 5.9 1 7 1L9 1C10.1 1 11 1.9 11 3L11 4"/><path stroke-width="1" d="M6.5 7L6.5 12M9.5 7L9.5 12"/>',
    "view-continuous": '<path stroke-opacity=".35" d="M6 15L10 15M6 12L10 12M6 4L10 4M6 1L10 1"/><path stroke-linecap="butt" d="M1 8L15 8"/>',
    "view-dual": '<path d="M8 2L8 14M1 4L1 12C1 13.1 1.9 14 3 14L13 14C14.1 14 15 13.1 15 12L15 4C15 2.9 14.1 2 13 2L3 2C1.9 2 1 2.9 1 4Z"/><path stroke-linecap="butt" stroke-opacity=".35" d="M3 6L6 6M6 9L3 9M13 9L10 9M10 6L13 6"/>',
    "view-more": '<path d="M9 14C9 14.55 8.55 15 8 15C7.45 15 7 14.55 7 14C7 13.45 7.45 13 8 13C8.55 13 9 13.45 9 14M9 8C9 8.55 8.55 9 8 9C7.45 9 7 8.55 7 8C7 7.45 7.45 7 8 7C8.55 7 9 7.45 9 8M9 2C9 2.55 8.55 3 8 3C7.45 3 7 2.55 7 2C7 1.45 7.45 1 8 1C8.55 1 9 1.45 9 2"/>',
    "view-refresh": '<path d="M11 7L15 7L15 3M13.13 11.75C11.58 14.44 8.35 15.65 5.41 14.65C2.47 13.66.65 10.73 1.06 7.65C1.46 4.58 3.98 2.22 7.08 2.01C8.83 1.9 10.5 2.5 11.75 3.58C12.71 4.41 15 7 15 7"/>',
    "view-restore": '<path d="M9 7L14 2M9 2L9 7L14 7M2 9L7 9L7 14M2 14L7 9"/>',
  };

  // Adwaita's, redrawn for the mockups where the Icon Library has no such twin.
  const REDRAWN = {
    "accessories-dictionary": '<path stroke-linecap="butt" stroke-linejoin="miter" d="M1 2v13h13V2"/><path stroke-width="1" d="M1 2.5c2.2-1.6 4.8-1.6 6.5 0 1.7-1.6 4.3-1.6 6.5 0M7.5 2.5v10M2 12c1.9-1.3 4.2-1.1 5.5.5 1.3-1.6 3.6-1.8 5.5-.5"/>',
    "avatar-default": '<g fill="currentColor" stroke="none"><circle cx="8" cy="4" r="3"/><path d="M6.5 8h3A4.5 4.5 0 0 1 14 12.5v1a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 13.5v-1A4.5 4.5 0 0 1 6.5 8z"/></g>',
    "dialog-warning": '<path fill="currentColor" stroke="none" fill-rule="evenodd" d="M6.8.8a1.37 1.37 0 0 1 2.4 0l6.6 12.3a1.3 1.3 0 0 1-1.1 1.9H1.3a1.3 1.3 0 0 1-1.1-1.9zM7 4v5a1 1 0 0 0 2 0V4zM8 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2z"/>',
    "document-edit": '<path fill="currentColor" stroke="none" fill-rule="evenodd" d="M1 15v-4.2l9.8-9.2a2.55 2.55 0 0 1 3.6 3.6L4.8 15zM11.2 4.6l-7.8 7.1 1.1 1.1 7.5-7.3z"/>',
    "document-open-recent": '<circle cx="8.5" cy="7.5" r="6.5"/><path stroke-width="1" d="M6.5 5.5l2 2 3-3"/>',
    "edit-clear": '<path fill="currentColor" stroke="none" fill-rule="evenodd" d="M6 2h7a3 3 0 0 1 3 3v6a3 3 0 0 1-3 3H6c-2.2 0-5.2-3.8-6-6 .8-2.2 3.8-6 6-6zM7.3 6.7L8.6 8 7.3 9.3a1 1 0 0 0 1.4 1.4L10 9.4l1.3 1.3a1 1 0 0 0 1.4-1.4L11.4 8l1.3-1.3a1 1 0 0 0-1.4-1.4L10 6.6 8.7 5.3a1 1 0 0 0-1.4 1.4z"/>',
    "folder-download": '<path d="M8 1v11M4 8l4 4 4-4"/><path stroke-linecap="butt" d="M2 15h12"/>',
    "font-x-generic": '<path d="M2 6h2a2 2 0 0 1 2 2v6H3.5a2.5 2.5 0 0 1 0-5H6M10 3v11h2.5a2.5 2.5 0 0 0 2.5-2.5v-1A2.5 2.5 0 0 0 12.5 8H10"/>',
    "insert-image": '<rect x="3" y="1" width="10" height="8" rx="1"/><g fill="currentColor" stroke="none"><path d="M5 7V6l1.6-1.4 1 .9L9.5 4 11 5.6V7z"/><path d="M5 12h6v1l-3 3-3-3z"/></g>',
    "insert-text": '<path stroke-linecap="butt" stroke-linejoin="miter" d="M4 1h6a2 2 0 0 1 2 2v7M12 9H6a2 2 0 0 1 0-4h6"/><path fill="currentColor" stroke="none" d="M5 12h6v1l-3 3-3-3z"/>',
    "list-add": '<path stroke-linecap="butt" d="M8 1v14M1 8h14"/>',
    "list-drag-handle": '<g fill="currentColor" stroke="none"><circle cx="4.5" cy="1.5" r="1.5"/><circle cx="10.5" cy="1.5" r="1.5"/><circle cx="4.5" cy="7.5" r="1.5"/><circle cx="10.5" cy="7.5" r="1.5"/><circle cx="4.5" cy="13.5" r="1.5"/><circle cx="10.5" cy="13.5" r="1.5"/></g>',
    "list-remove": '<path stroke-linecap="butt" d="M1 8h14"/>',
    "pan-down": '<path d="M4 7l4 4 4-4"/>',
    "pan-end": '<path d="M7 4l4 4-4 4"/>',
    "preferences-system": '<path stroke-width="3" d="M1.6 14.4l3.6-3.6"/><path stroke-width="1" d="M5.5 10.5L13 3"/><path fill="currentColor" stroke="none" d="M14.1 0l1.9 1.9-1.4 2-1.4.3-1.4-1.4.3-1.4z"/><g fill="currentColor" stroke="none"><path d="M2.3.1a4 4 0 0 1 4.4 5L8 6.4 6.4 8 5.1 6.7a4 4 0 0 1-5-4.4l2.3 2.3 1.7-.5.5-1.7z"/><path d="M13.7 15.9a4 4 0 0 1-4.4-5L8.1 9.7l1.6-1.6 1.2 1.2a4 4 0 0 1 5 4.4l-2.3-2.3-1.7.5-.5 1.7z"/></g>',
    "starred": '<path fill="currentColor" stroke="none" d="M7.06.64a1 1 0 0 1 1.88 0l1.35 4.4 4.7-.02a1 1 0 0 1 .6 1.78l-3.7 2.63 1.9 4.97a1 1 0 0 1-1.5 1.16L8 12.2l-4.3 3.36a1 1 0 0 1-1.5-1.16l1.9-4.97L.4 6.8a1 1 0 0 1 .6-1.78l4.7.02z"/>',
    "text-x-generic": '<path d="M5 2h4.6L13 5.4V13a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z"/><path fill="currentColor" stroke="none" d="M9 2v3a1 1 0 0 0 1 1h3z"/>',
    "value-decrease": '<path stroke-linecap="butt" d="M3 8h10"/>',
    "value-increase": '<path stroke-linecap="butt" d="M8 3v10M3 8h10"/>',
    "view-conceal": '<g mask="url(#i-cut)" fill="currentColor" stroke="none"><path fill-rule="evenodd" d="M.2 8C1.9 4.5 4.8 2 8 2s6.1 2.5 7.8 6c-1.7 3.5-4.6 6-7.8 6S1.9 11.5.2 8zM8 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8z"/><circle cx="8" cy="8" r="2"/></g><path stroke-width="1.5" d="M1.5 1.5l13 13"/>',
    "view-list-bullet": '<path d="M7 3h7M7 8h7M7 13h7"/><g fill="currentColor" stroke="none"><rect x="2" y="2" width="2" height="2" rx=".5"/><rect x="2" y="7" width="2" height="2" rx=".5"/><rect x="2" y="12" width="2" height="2" rx=".5"/></g>',
    "view-paged": '<rect x="2" y="1" width="10" height="11" rx="2"/><path stroke-linecap="butt" stroke-opacity=".35" d="M5 5h4M5 8h4"/><path d="M15 5v7a3 3 0 0 1-3 3H6"/>',
    "view-reveal": '<path fill="currentColor" stroke="none" fill-rule="evenodd" d="M.2 8C1.9 4.5 4.8 2 8 2s6.1 2.5 7.8 6c-1.7 3.5-4.6 6-7.8 6S1.9 11.5.2 8zM8 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8z"/><circle fill="currentColor" stroke="none" cx="8" cy="8" r="2"/>',
    "web-browser": '<path stroke-linecap="butt" d="M2.2 9.6A6 6 0 1 1 9 13.9"/><path fill="currentColor" stroke="none" d="M8 4.8v10.4l-2.2-2.2-1.3 2.6a1 1 0 0 1-1.8-.8L4 12H1z"/><path fill="currentColor" stroke="none" fill-opacity=".35" d="M3.2 6.6l2.2-2.9 1.6-.4-.4 1.7-2.8 2.9zM9 3.6l3 .5 1 2.4.1 2.2-1.6 3.6-1.1.4L10.2 9 9 8.2z"/>',
    "window-close": '<path d="M5 5l6 6M11 5l-6 6"/>',
    "window-maximize": '<path stroke-linejoin="miter" d="M5 5h6v6H5z"/>',
    "window-minimize": '<path stroke-linecap="butt" d="M4 11h8"/>',
  };

  // The same note, on the reading page: the colored box of the marker is its
  // frame, so only the lines are drawn.
  const MARKER = { "note-marker": '<path d="M3.5 4.5h9M3.5 8h9M3.5 11.5h5.5"/>' };

  // What a stroke crosses (the cloud, the eye) is cut 1 px beside it.
  const CUT = '<mask id="i-cut" maskUnits="userSpaceOnUse" x="-1" y="-1" width="18" height="18"><path fill="#fff" stroke="none" d="M-1-1h18v18H-1z"/><path stroke="#000" stroke-width="2.6" stroke-linecap="butt" d="M-1.5.5l16 16"/></mask>';

  const icons = { ...NEW, ...KIT, ...TWINS, ...REDRAWN, ...MARKER };
  const masks = Object.entries(icons).map(([name, shapes]) => `<mask id="m-${name}" maskUnits="userSpaceOnUse" x="0" y="0" width="16" height="16">${shapes}</mask>`);
  const symbols = Object.keys(icons).map((name) => `<symbol id="i-${name}" viewBox="0 0 16 16"><path fill="currentColor" stroke="none" mask="url(#m-${name})" d="M0 0h16v16H0z"/></symbol>`);
  document.body.insertAdjacentHTML("afterbegin", `<svg width="0" height="0" style="position: absolute; color: #fff" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${CUT}${masks.join("")}${symbols.join("")}</svg>`);
})();
