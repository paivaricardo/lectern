/*
 * SPDX-FileCopyrightText: 2026 Ricardo Paiva
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

/*
 * Lectern design mockups: Discover (TAR-023)
 *
 * Fills the frame of discover.html and drives it: the sidebar tree, the
 * scope's list, the preview, keyboard triage with Undo, Manage
 * Subscriptions, Add a Subscription and New Topic. It runs after
 * mockup.js and uses its global `Mockup` (theme, tooltips, popovers,
 * toasts, the shell's panes).
 *
 * URL parameters, besides mockup.js's theme, accent, tooltip, popover and
 * controls:
 *
 *   scope=<id>          all, g:<group>, s:<site>, f:<feed>, t:<topic>
 *   item=<id>|none      the cursor, which the preview shows
 *   page=<page>         narrow: sections, list (the default), preview
 *   sidebar=open|hidden the sections pane (narrow: the sections page)
 *   groupby=site        Group by Site in the scope
 *   expand=<ids>, collapse=<ids>   tree rows (groups or sites), by id
 *   triage=demo         after a little triage: items seen, one saved, one
 *                       dismissed, and the toast
 *   triage=seen         after Shift+X: the seen items dismissed, and the toast
 *   search=<text>       the search bar, open with this text
 *   state=empty         the first run
 *   banner=offline      the offline banner
 *   fail=<feed>         that feed fails (wire-opinion, at a site with several)
 *   updating=1          the sidebar's status while Discover updates
 *   add=<state>         Add a Subscription: searching, found or missing
 *                       (with popover=add-popover)
 *   context=<scope>     the context menu of a tree row
 *   manage=<page>       Manage Subscriptions: root, or a site's id
 *   drag=<site>:<group> a site dragged over a group (with manage=root)
 *   msearch=<text>      the search in Manage Subscriptions
 *   version=<n>         the preview shows the n-th other version of a story
 *   scroll=<0..1>       scroll the preview
 */

"use strict";

/* ===========================================================================
 * Made-up content. Every site, author and article is fictional.
 * ======================================================================== */

const TILE = {
  blue: "#3584e4", teal: "#2190a4", green: "#3a944a", yellow: "#c88800", orange: "#ed5b00",
  red: "#e62d42", pink: "#d56199", purple: "#9141ac", slate: "#6f8396", brown: "#986a44",
};

const GROUPS = [
  { id: "news", name: "News" },
  { id: "tech", name: "Technology" },
  { id: "design", name: "Design" },
  { id: "food", name: "Food" },
  { id: "outdoors", name: "Outdoors" },
];

/* Sites. A site with `feeds` publishes several (the sections of a paper);
   the others have one, at `feed`. */
const SITES = {
  wire: {
    name: "The Morning Wire", tile: TILE.blue, group: "news", host: "morningwire.example", every: 30,
    description: "A morning briefing on the city and the world, with sections for science and opinion.",
    feeds: [
      { id: "wire-top", name: "Top Stories", path: "/feeds/top.xml", on: true },
      { id: "wire-science", name: "Science", path: "/feeds/science.xml", on: true },
      { id: "wire-opinion", name: "Opinion", path: "/feeds/opinion.xml", on: true },
      { id: "wire-sport", name: "Sport", path: "/feeds/sport.xml", on: false },
    ],
  },
  citydesk: { name: "City Desk", tile: TILE.teal, group: "news", host: "citydesk.example", feed: "/rss", every: 30,
    description: "Local news: the council, schools, transit and the parks." },
  northside: { name: "Northside Bulletin", tile: TILE.green, group: "news", host: "northside.example", feed: "/feed/", every: 60,
    description: "A neighborhood paper, written by the people who live there." },
  harbor: { name: "Harbor Gazette", tile: TILE.brown, group: "news", host: "harborgazette.example", feed: "/atom.xml", every: 60, muted: true,
    description: "News from the port towns along the coast." },
  kernel: { name: "Kernel Notes", tile: TILE.slate, group: "tech", host: "kernelnotes.example", feed: "/index.xml", every: 30,
    description: "Notes on systems programming, compilers and the tools around them, by one engineer with too many side projects." },
  lowtech: { name: "Low Tech Review", tile: TILE.orange, group: "tech", host: "lowtech.example", feed: "/feed.xml", every: 180,
    description: "Small, durable and repairable technology, reviewed slowly." },
  panel: { name: "Panel & Pixel", tile: TILE.teal, group: "tech", host: "panelandpixel.example", feed: "/rss.xml", every: 60,
    description: "Comics, drawing tools and the craft of telling a story in panels.",
    error: { since: "Monday", last: "Monday, 14:10", detail: "The site answered that the feed is not there (error 404)." } },
  workbench: { name: "Workbench Weekly", tile: TILE.blue, group: "tech", host: "workbench.example", feed: "/feed", every: 1440,
    description: "Tools, jigs and projects for a small workshop." },
  specimen: { name: "Specimen", tile: TILE.red, group: "design", host: "specimen.example", feed: "/feed.json", every: 60,
    description: "Type design, one typeface at a time." },
  margin: { name: "Margin Notes", tile: TILE.pink, group: "design", host: "marginnotes.example", feed: "/feed.xml", every: 60,
    description: "Essays on layout, books and reading." },
  crumb: { name: "Crumb Journal", tile: TILE.yellow, group: "food", host: "crumbjournal.example", feed: "/rss", every: 180,
    description: "Bread, mostly. Sometimes cake." },
  slowpot: { name: "The Slow Pot", tile: TILE.purple, group: "food", host: "slowpot.example", feed: "/feed/", every: 180,
    description: "Recipes that take their time." },
  fieldnotes: { name: "Field Notes", tile: TILE.green, group: "outdoors", host: "fieldnotes.example", feed: "/feed.xml", every: 180,
    description: "Walks, maps and the plants along the way." },
  trail: { name: "Trail & Ledger", tile: TILE.brown, group: "outdoors", host: "trailandledger.example", feed: "/rss.xml", every: 1440,
    description: "Long walks, written up honestly." },
};

/* One feed failing at a site with several, for fail=<feed> and the menu. */
const FEED_ERROR = { since: "Tuesday", last: "Tuesday, 18:00", detail: "The address now leads to a web page, not to a feed." };

/* Topics: words that cross every site. Matched against titles and
   summaries, whole words, ignoring case. */
const TOPICS = [
  { id: "rust", name: "Rust", words: ["rust", "cargo", "crates.io"] },
  { id: "gnome", name: "GNOME", words: ["gnome", "gtk", "libadwaita"] },
  { id: "type", name: "Typography", words: ["typeface", "serif", "margins", "type design"] },
  { id: "transit", name: "Transit", words: ["bus", "buses", "rail", "tram", "ferry", "commute"] },
];

/* Suggested by the categories the feeds publish. */
const SUGGESTIONS = [
  { name: "Bread", words: ["bread", "starter", "sourdough"] },
  { name: "Hiking", words: ["trail", "hike", "ridge"] },
  { name: "Solar", words: ["solar", "battery", "panels"] },
  { name: "Local Politics", words: ["council", "vote", "election"] },
];

const DAYS = ["Today", "Yesterday", "Wednesday", "Tuesday", "Monday"];
const DAYS_SHORT = ["Today", "Yesterday", "Wed", "Tue", "Mon"];

/* Lead images: small flat compositions standing in for photos (the shell's). */
let artId = 0;
const ART = {
  lamp: () => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#1a5fb4"/><path d="M26 18h12l6 14H20z" fill="#f8e45c"/><path d="M20 32h24L56 64H8z" fill="#f8e45c" opacity=".25"/><rect x="31" y="6" width="2" height="12" fill="#241f31"/></svg>`,
  code: () => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#241f31"/><g stroke-width="4" stroke-linecap="round"><path d="M10 14h14" stroke="#c061cb"/><path d="M28 14h18" stroke="#62a0ea"/><path d="M16 23h22" stroke="#57e389"/><path d="M16 32h10" stroke="#f8e45c"/><path d="M30 32h20" stroke="#62a0ea"/><path d="M22 41h18" stroke="#ffa348"/><path d="M16 50h8" stroke="#c061cb"/><path d="M10 59h12" stroke="#57e389"/></g></svg>`,
  winter: (i) => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><defs><linearGradient id="a${i}" x2="0" y2="1"><stop offset="0" stop-color="#a7c6ec"/><stop offset="1" stop-color="#f6f5f4"/></linearGradient></defs><rect width="64" height="64" fill="url(#a${i})"/><circle cx="44" cy="22" r="8" fill="#fff"/><circle cx="44" cy="22" r="13" fill="#fff" opacity=".35"/><path d="M0 50l16-20 10 12 12-18 26 26v14H0z" fill="#77767b"/><path d="M16 30l5 6-4-1-3 2zM38 24l6 9-5-2-4 2z" fill="#fff"/><path d="M0 56l20-8 18 6 26-6v16H0z" fill="#fff"/></svg>`,
  web: () => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#99c1f1"/><g stroke="#fff" stroke-width="1.5" opacity=".8"><path d="M14 18L32 30 50 14M32 30L20 48 44 50 32 30M50 14L56 36 44 50"/></g><g fill="#fff"><circle cx="14" cy="18" r="4"/><circle cx="50" cy="14" r="3"/><circle cx="32" cy="30" r="5"/><circle cx="20" cy="48" r="3.5"/><circle cx="44" cy="50" r="4"/><circle cx="56" cy="36" r="2.5"/></g><circle cx="32" cy="30" r="2" fill="#1a5fb4"/></svg>`,
  type: () => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#f6f5f4"/><path d="M4 46h56" stroke="#e01b24" stroke-width="1.5"/><path d="M4 22h56" stroke="#e01b24" stroke-width="1" opacity=".4"/><text x="31" y="46" text-anchor="middle" font-family="Noto Serif Display, Noto Serif, serif" font-size="40" font-weight="700" fill="#241f31">Ag</text></svg>`,
  bread: () => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#3d3846"/><ellipse cx="32" cy="36" rx="24" ry="17" fill="#b5835a"/><ellipse cx="32" cy="33" rx="22" ry="14" fill="#cdab8f"/><g stroke="#f6d9b0" stroke-width="2.5" stroke-linecap="round" fill="none"><path d="M18 30c6-5 10-5 14 0M30 26c6-4 10-4 15 1M22 38c6-4 12-4 18 1"/></g></svg>`,
  rails: () => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#c0bfbc"/><path d="M0 40h64v24H0z" fill="#77767b"/><g stroke="#5e5c64" stroke-width="3"><path d="M24 40L8 64M40 40l16 24"/></g><g stroke="#986a44" stroke-width="2"><path d="M22 44h20M19 49h26M15 55h34M11 61h42"/></g><rect x="22" y="22" width="20" height="14" rx="3" fill="#e01b24"/><rect x="25" y="25" width="14" height="5" rx="1" fill="#99c1f1"/></svg>`,
  river: (i) => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><defs><linearGradient id="a${i}" x2="0" y2="1"><stop offset="0" stop-color="#8ff0a4"/><stop offset="1" stop-color="#26a269"/></linearGradient></defs><rect width="64" height="64" fill="url(#a${i})"/><path d="M40 -4c-14 10 10 20-6 30S10 40 26 68" stroke="#62a0ea" stroke-width="9" fill="none" stroke-linecap="round"/><path d="M40 -4c-14 10 10 20-6 30S10 40 26 68" stroke="#99c1f1" stroke-width="2" fill="none" stroke-dasharray="3 6"/></svg>`,
  jar: () => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#57e389"/><rect x="20" y="10" width="24" height="7" rx="2" fill="#865e3c"/><path d="M18 22c0-3 2-5 5-5h18c3 0 5 2 5 5v30c0 3-2 5-5 5H23c-3 0-5-2-5-5z" fill="#fff" opacity=".55"/><path d="M20 34h24v18c0 2-1.5 3.5-3.5 3.5h-17c-2 0-3.5-1.5-3.5-3.5z" fill="#c88800" opacity=".75"/></svg>`,
  paper: () => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#deddda"/><rect x="14" y="8" width="36" height="50" rx="2" fill="#fff"/><g stroke="#9a9996" stroke-width="2" stroke-linecap="round"><path d="M24 18h16M24 24h16M24 30h16M24 36h16M24 42h10"/></g></svg>`,
  desktop: (i) => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><defs><linearGradient id="a${i}" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#813d9c"/><stop offset="1" stop-color="#1a5fb4"/></linearGradient></defs><rect width="64" height="64" fill="url(#a${i})"/><rect x="12" y="16" width="40" height="30" rx="4" fill="#fafafb"/><rect x="12" y="16" width="40" height="7" rx="3" fill="#ebebed"/><circle cx="47" cy="19.5" r="1.6" fill="#9a9996"/><rect x="17" y="28" width="16" height="2.5" rx="1.2" fill="#c0bfbc"/><rect x="17" y="34" width="24" height="2.5" rx="1.2" fill="#deddda"/></svg>`,
  tide: () => `<svg viewBox="0 0 64 64" preserveAspectRatio="xMidYMid slice"><rect width="64" height="64" fill="#62a0ea"/><path d="M0 34c8-5 16-5 24 0s16 5 24 0 12-4 16-2v32H0z" fill="#1a5fb4"/><path d="M0 44c8-5 16-5 24 0s16 5 24 0 12-4 16-2v22H0z" fill="#1c3f72"/><circle cx="46" cy="16" r="6" fill="#f6f5f4"/></svg>`,
};
function art(key) {
  artId += 1;
  return ART[key](`${key}${artId}`);
}

/* Items, newest first. `day` indexes DAYS. `also` lists the same story on
   other sites, joined into one item (the first published leads). `full`
   marks a feed that publishes the whole text, not an excerpt. */
const ITEMS = [
  { id: "d1", site: "wire", feed: "wire-top", day: 0, time: "8:40", minutes: 4, art: "lamp", author: "Ana Ribeiro",
    title: "City Council Approves Year-Round Night Buses",
    dek: "Three new lines will run every night from March, after a two-year trial in the summer months.",
    body: [
      "The council voted on Tuesday evening to keep the night network running all year. Riders had asked for it in every survey since the trial began, and the numbers backed them: on summer weekends, the three trial lines carried more passengers after midnight than some day routes carry at noon.",
      "The new timetable starts in March. Buses will leave the central station every twenty minutes until two, then every forty minutes until the first morning trains. Fares stay the same as during the day.",
    ],
    also: [
      { site: "citydesk", title: "Night Buses to Run All Year From March", time: "9:05" },
      { site: "northside", title: "Night Network Made Permanent After Trial", time: "9:30" },
    ] },
  { id: "d2", site: "kernel", day: 0, time: "7:15", minutes: 12, art: "code", author: "Tomas Lind", full: true,
    title: "A Gentle Introduction to Async Traits",
    dek: "What changed in Rust, what still needs a crate, and how to choose between them.",
    body: [
      "Async functions in traits used to need a macro and a heap allocation for every call. For most code, that is no longer true, and the change is small enough to miss.",
      "This post walks through a toy cache written three ways, then measures them. The short version: reach for the plain language feature first, and keep the crate for the cases it still covers, such as traits used as trait objects.",
    ] },
  { id: "d3", site: "citydesk", day: 0, time: "6:50", minutes: 3,
    title: "Library Hours Extended Through Winter",
    dek: "Branches will stay open until nine on weekdays from next month, and the central library opens on Sundays.",
    body: ["The extended hours start on the first of the month and run until the spring equinox."] },
  { id: "d4", site: "workbench", day: 0, time: "6:20", minutes: 8,
    title: "Building a Grinder Stand From Offcuts",
    dek: "A sturdy stand from the scrap pile, with a drawer for the spare wheels.",
    body: ["Every workshop has a pile of offcuts too good to burn and too small to use. This stand needs nothing else."] },
  { id: "d5", site: "wire", feed: "wire-science", day: 0, time: "5:45", minutes: 6, art: "winter",
    title: "Why the Lake Froze Late This Year",
    dek: "A warm autumn kept the water above four degrees for weeks longer than usual.",
    body: ["Ice forms only once the whole lake has cooled below four degrees, and this year the deep water took its time."] },
  { id: "d6", site: "specimen", day: 0, time: "5:10", minutes: 6, art: "type",
    title: "Specimen Spotlight: A Workhorse Serif",
    dek: "Sturdy, legible and plain on purpose: a close look at a book face built for long reading.",
    body: ["Some typefaces are made to be admired. This one was made to disappear behind the text, and it does that very well."] },
  { id: "d7", site: "kernel", day: 1, time: "18:20", minutes: 9, author: "Tomas Lind", full: true,
    title: "Profiling Without Guesswork",
    dek: "Measure first, then optimize: a workflow that fits in an afternoon.",
    body: ["Most slow programs are slow in one place. The trick is finding it before you start rewriting the rest."] },
  { id: "d8", site: "margin", day: 1, time: "16:00", minutes: 5, art: "paper",
    title: "The Case for Wider Margins",
    dek: "Why the white space around a block of text does more work than it seems.",
    body: ["A margin is where the thumb rests, where the eye turns, and where a reader writes back."] },
  { id: "d9", site: "lowtech", day: 1, time: "14:05", minutes: 7, art: "web",
    title: "The Return of the Web Directory",
    dek: "Hand-curated lists of good sites are back, and for some things they beat search.",
    body: ["Before search engines, people found sites through lists other people kept. A new generation of those lists is quietly thriving."] },
  { id: "d20", site: "harbor", day: 1, time: "12:00", minutes: 2,
    title: "Ferry Timetable Changes for the Holidays",
    dek: "Fewer crossings on the public holidays, and an extra late boat on New Year’s Eve.",
    body: ["The changes run from the twentieth until the second week of January."] },
  { id: "d10", site: "crumb", day: 1, time: "11:30", minutes: 10, art: "bread",
    title: "A Week of Bread From One Starter",
    dek: "Seven loaves, one jar, and a schedule that fits around a working day.",
    body: ["Feed it in the morning, mix at lunch, shape after dinner and bake before breakfast."] },
  { id: "d11", site: "wire", feed: "wire-top", day: 1, time: "9:10", minutes: 3, art: "rails",
    title: "Rail Strike Talks Resume Monday",
    dek: "Unions and operators return to the table after a week without an agreement.",
    body: ["Both sides said they hoped to reach a deal before the holiday timetable begins."],
    also: [{ site: "northside", title: "Rail Unions Agree to a New Round of Talks", time: "10:02" }] },
  { id: "d12", site: "northside", day: 1, time: "8:15", minutes: 2,
    title: "Saturday Market Moves Indoors for Winter",
    dek: "The stalls move to the old flour mill from the first weekend of the month.",
    body: ["Thirty stalls, the same hours, and a roof at last."] },
  { id: "d13", site: "kernel", day: 1, time: "7:40", minutes: 15, art: "desktop", author: "Tomas Lind", full: true,
    title: "Writing a Small GTK App in Rust, One Widget at a Time",
    dek: "A notes app in four steps: a window, a list, a model and a little state.",
    body: ["We start with an empty window and end with something you could use every day. Each step adds one idea and nothing else."] },
  { id: "d14", site: "fieldnotes", day: 2, time: "16:40", minutes: 8, art: "river",
    title: "Mapping the Old Mill Trail",
    dek: "Eleven kilometers along the river, with the ruins, the springs and a bench at every bend.",
    body: ["The trail follows the mill race for the first half, then climbs to the old quarry."] },
  { id: "d15", site: "wire", feed: "wire-opinion", day: 2, time: "12:00", minutes: 5, author: "Iris Okafor",
    title: "In Praise of the Slow Commute",
    dek: "The bus takes longer than the car. That might be the point.",
    body: ["Forty minutes with a book is not lost time. It may be the only quiet hour of the day."] },
  { id: "d16", site: "lowtech", day: 2, time: "10:20", minutes: 6,
    title: "Solar Power for a Balcony Office",
    dek: "Two panels, one battery and a laptop: what a small setup can and cannot run.",
    body: ["A laptop, a lamp and a router are easy. A kettle is not, and that is fine."] },
  { id: "d17", site: "slowpot", day: 2, time: "9:10", minutes: 7, art: "jar",
    title: "Beans, Slowly",
    dek: "Soak overnight, cook for hours, and stop worrying about the clock.",
    body: ["Dried beans ask for patience, not skill."] },
  { id: "d18", site: "trail", day: 2, time: "7:30", minutes: 9,
    title: "Ten Kilometers of Ridge and One Thermos of Tea",
    dek: "A winter walk above the tree line, and what to pack for it.",
    body: ["Start early, turn back at noon whatever the summit says, and keep the tea for the cold part."] },
  { id: "d19", site: "panel", day: 4, time: "14:10", minutes: 4,
    title: "Inking Without a Brush",
    dek: "Pens, markers and the line weight you can get from each.",
    body: ["A brush gives the most range, but a good pen held at the right angle comes close."] },
];

/* What Add a Subscription finds at an address (one invented site). */
const FOUND = {
  name: "Tidewater Almanac", tile: TILE.teal, description: "Tides, weather and stories from the estuary.",
  feeds: [
    { id: "tide-articles", name: "Articles", path: "/feed.xml", on: true },
    { id: "tide-tables", name: "Tide Tables", path: "/tides.xml", on: true },
    { id: "tide-podcast", name: "Podcast", path: "/podcast.xml", on: false },
  ],
};

const FREQUENCIES = [
  { minutes: 15, label: "Every 15 Minutes" },
  { minutes: 30, label: "Every 30 Minutes" },
  { minutes: 60, label: "Every Hour" },
  { minutes: 180, label: "Every 3 Hours" },
  { minutes: 1440, label: "Once a Day" },
];
const DEFAULT_FREQUENCY = 30;

/* ===========================================================================
 * State.
 * ======================================================================== */

const state = {
  scope: "all",
  cursor: null,
  seen: new Set(),
  marked: new Set(),        // seen only through Mark All as Seen, for its Undo
  gone: new Map(),          // id -> "saved" | "dismissed"
  expanded: new Set(["news", "tech", "wire"]),
  groupBy: new Set(),       // scopes grouped by site
  query: "",
  empty: false,
  offline: false,
  updating: false,
  updated: "10 minutes ago",
  version: 0,               // the preview's version of a story (0 = the lead)
  undo: [],
  manage: { open: false, page: "root", query: "", search: false, edit: null, feeds: new Set() },
  menuGroup: null,
  renameMode: "rename",
  context: null,
  add: { state: "idle", host: "", group: "", feeds: {} },
  topicEdit: null,
};

/* ===========================================================================
 * Helpers.
 * ======================================================================== */

const $ = (id) => document.getElementById(id);
const icon = (name, cls = "icon") => `<svg class="${cls}" aria-hidden="true"><use href="#${name}"/></svg>`;
const esc = (text) => String(text).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
const narrow = () => Mockup.media.narrow.matches;

function initial(name) { return name.replace(/^The /, "")[0]; }

function favicon(siteId, size = "") {
  const site = SITES[siteId];
  return `<span class="favicon${size ? ` ${size}` : ""}" style="--tile: ${site.tile}" aria-hidden="true">${esc(initial(site.name))}</span>`;
}

function listJoin(names) {
  if (names.length <= 1) return names.join("");
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

function frequencyLabel(minutes) {
  const f = FREQUENCIES.find((x) => x.minutes === minutes);
  return f ? f.label : `Every ${minutes} Minutes`;
}
/* "every 30 minutes", for sentences. */
function frequencyText(minutes) {
  return frequencyLabel(minutes).toLowerCase();
}

function capitalize(text) { return text.charAt(0).toUpperCase() + text.slice(1); }

function groupName(id) {
  const g = GROUPS.find((x) => x.id === id);
  return g ? g.name : "Ungrouped";
}

function sitesIn(groupId) {
  return Object.keys(SITES).filter((id) => SITES[id].group === groupId)
    .sort((a, b) => SITES[a].name.replace(/^The /, "").localeCompare(SITES[b].name.replace(/^The /, "")));
}

function followedFeeds(siteId) {
  const site = SITES[siteId];
  return site && site.feeds ? site.feeds.filter((f) => f.on) : [];
}

function feedOwner(feedId) {
  return Object.keys(SITES).find((id) => (SITES[id].feeds || []).some((f) => f.id === feedId));
}

function feedById(feedId) {
  const owner = feedOwner(feedId);
  return owner && SITES[owner].feeds.find((f) => f.id === feedId);
}

function feedName(feedId) {
  const feed = feedById(feedId);
  return feed ? feed.name : "";
}

/* The single feed of a site, in the shape of the others. */
function feedsOf(sid) {
  const site = SITES[sid];
  return site.feeds || [{ id: sid, name: "", path: site.feed }];
}

function feedAddress(sid, feed) { return feed.path.startsWith("http") ? feed.path : `https://${SITES[sid].host}${feed.path}`; }

function topicById(id) { return TOPICS.find((t) => t.id === id); }

function topicRegex(topic) {
  const words = topic.words.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  return new RegExp(`\\b(${words.join("|")})\\b`, "i");
}

function itemTopics(item) {
  return TOPICS.filter((t) => topicRegex(t).test(`${item.title} ${item.dek}`)).map((t) => t.id);
}

function followed(version) {
  const site = SITES[version.site];
  if (!site) return false;
  if (!version.feed || !site.feeds) return true;
  return site.feeds.some((f) => f.id === version.feed && f.on);
}

/* An item is a story with one version per site that published it. A scope
   shows one row per story: a site or a feed shows its own version, a group
   the first one among its sites, and the rest the first one of all. Muted
   sites show their versions only in their own scope. The story has one id,
   so seen, saved and dismissed hold for every version and every scope. */
function versions(item, scope = state.scope) {
  const { kind, id } = parseScope(scope);
  const own = (v) => (kind === "s" && v.site === id) || (kind === "f" && v.feed === id);
  const near = (v) => own(v) || (kind === "g" && SITES[v.site].group === id);
  const all = [{ site: item.site, feed: item.feed, title: item.title, time: item.time, author: item.author }, ...(item.also || [])]
    .filter((v) => followed(v) && (own(v) || !SITES[v.site].muted));
  return [...all.filter(near), ...all.filter((v) => !near(v))];
}

function lead(item, scope = state.scope) { return versions(item, scope)[0]; }

/* The version on screen in the preview. */
function shownVersion(item) {
  const all = versions(item);
  return all[Math.min(state.version, all.length - 1)];
}

function parseScope(scope) {
  const index = scope.indexOf(":");
  return index < 0 ? { kind: scope, id: "" } : { kind: scope.slice(0, index), id: scope.slice(index + 1) };
}

function inScope(item, scope) {
  if (state.gone.has(item.id)) return false;
  const first = lead(item, scope);
  if (!first) return false;
  const { kind, id } = parseScope(scope);
  if (kind === "s") return first.site === id;
  if (kind === "f") return first.feed === id;
  const topics = itemTopics(item);
  if (kind === "t") return topics.includes(id);
  if (topics.some((t) => topicById(t).muted)) return false;
  return kind === "all" || (kind === "g" && SITES[first.site].group === id);
}

/* By date, newest first, with the time of the version the scope shows. */
function scopeItems(scope = state.scope) {
  if (state.empty) return [];
  const minutes = (item) => { const [h, m] = lead(item, scope).time.split(":"); return h * 60 + Number(m); };
  return ITEMS.filter((item) => inScope(item, scope)).sort((a, b) => a.day - b.day || minutes(b) - minutes(a));
}

function newCount(scope) {
  return scopeItems(scope).filter((item) => !state.seen.has(item.id)).length;
}

function scopeExists(scope) {
  const { kind, id } = parseScope(scope);
  if (kind === "all") return true;
  if (kind === "g") return GROUPS.some((g) => g.id === id) || (id === "none" && sitesIn("none").length > 0);
  if (kind === "s") return !!SITES[id];
  if (kind === "f") { const owner = feedOwner(id); return !!owner && followedFeeds(owner).some((f) => f.id === id); }
  if (kind === "t") return !!topicById(id);
  return false;
}

function scopeLabel(scope) {
  const { kind, id } = parseScope(scope);
  if (kind === "g") return groupName(id);
  if (kind === "s") return SITES[id].name;
  if (kind === "f") return feedName(id);
  if (kind === "t") return topicById(id).name;
  return "All Items";
}

/* Group by Site applies to All Items and groups. */
function canGroupBySite(scope = state.scope) {
  const { kind } = parseScope(scope);
  return kind === "all" || kind === "g";
}

function groupedBySite() {
  return canGroupBySite() && state.groupBy.has(state.scope);
}

/* The items in the order the list shows them: by date, or by site (sites
   in the order of their newest item, each site's items by date). */
function visibleItems() {
  let items = scopeItems();
  const q = state.query.trim().toLowerCase();
  if (q) items = items.filter((item) => `${lead(item).title} ${item.dek} ${SITES[lead(item).site].name}`.toLowerCase().includes(q));
  if (groupedBySite()) {
    const order = [];
    items.forEach((item) => { if (!order.includes(lead(item).site)) order.push(lead(item).site); });
    items = order.flatMap((site) => items.filter((item) => lead(item).site === site));
  }
  return items;
}

/* The item every key and button acts on. One that the list does not show
   (a search leaves it out) is never it. */
function cursorItem() {
  return visibleItems().find((item) => item.id === state.cursor) || null;
}

function siteCount() { return Object.keys(SITES).length; }

/* Errors belong to feeds. What fails at a site: one entry per followed feed
   with an error; `name` is empty when the site has a single feed. */
function failures(sid) {
  const site = SITES[sid];
  if (!site) return [];
  if (!site.feeds) return site.error ? [{ id: sid, name: "", error: site.error }] : [];
  return site.feeds.filter((f) => f.on && f.error).map((f) => ({ id: f.id, name: f.name, error: f.error }));
}

/* What the window warns about. Offline, only the offline banner speaks. */
function alerts(sid) { return state.offline ? [] : failures(sid); }

/* "Could not update since Monday", "Opinion could not update since Tuesday". */
function alertText(list, named = true) {
  if (list.length > 1) return `${list.length} feeds could not update`;
  const [{ name, error }] = list;
  return `${name && named ? `${name} could not` : "Could not"} update since ${error.since}`;
}

/* ===========================================================================
 * The area switcher (the other areas open the shell mockup).
 * ======================================================================== */

const AREAS = [
  { key: "discover", label: "Discover", title: "Discover", icon: "i-compass", accel: "Ctrl+1" },
  { key: "toread", label: "To Read", title: "To Read", icon: "i-user-bookmarks", accel: "Ctrl+2" },
  { key: "documents", label: "Documents", title: "My Documents", icon: "i-text-x-generic", accel: "Ctrl+3" },
  { key: "books", label: "Books", title: "Books", icon: "i-book", accel: "Ctrl+4" },
];

function renderAreaSwitcher() {
  const buttons = (ids) => AREAS.map((area) => `<button role="tab"${ids ? ` id="area-${area.key}"` : ""} data-area="${area.key}" aria-selected="${area.key === "discover"}" title="${esc(area.title)} (${area.accel})">${icon(area.icon)}<span>${esc(area.label)}</span></button>`).join("");
  $("area-switcher").innerHTML = buttons(true);
  $("area-switcher-bar").innerHTML = buttons(false);
}

function openArea(key) {
  if (key === "discover") return;
  const theme = document.documentElement.dataset.theme;
  window.location.href = `shell.html?area=${key}${theme ? `&theme=${theme}` : ""}`;
}

/* ===========================================================================
 * The sidebar: a tree list (GtkListView + GtkTreeListModel), with section
 * titles from its header factory.
 * ======================================================================== */

function treeSections() {
  const sections = [{ header: null, rows: [{ scope: "all", label: "All Items", icon: "i-application-rss+xml", depth: 0 }] }];
  if (state.empty) return sections;

  const groups = { header: "Groups", action: { command: "manage", icon: "i-sliders", title: "Manage Subscriptions…" }, rows: [] };
  const groupIds = GROUPS.map((g) => g.id);
  if (sitesIn("none").length) groupIds.push("none");
  groupIds.forEach((gid) => {
    const open = state.expanded.has(gid);
    groups.rows.push({ scope: `g:${gid}`, label: groupName(gid), icon: "i-folder", depth: 0, kind: "group", expandable: true, expanded: open, id: gid });
    if (!open) return;
    sitesIn(gid).forEach((sid) => {
      const site = SITES[sid];
      const feeds = followedFeeds(sid);
      const expandable = feeds.length > 1;
      const siteOpen = expandable && state.expanded.has(sid);
      const failing = alerts(sid);
      groups.rows.push({ scope: `s:${sid}`, label: site.name, favicon: sid, depth: 1, kind: "site", expandable, expanded: siteOpen, id: sid, muted: site.muted, alert: !siteOpen && failing.length ? alertText(failing) : "", healthy: feeds.length > failing.length && !!site.feeds });
      if (siteOpen) {
        feeds.forEach((feed) => {
          const fails = failing.filter((f) => f.id === feed.id);
          groups.rows.push({ scope: `f:${feed.id}`, label: feed.name, icon: "i-application-rss+xml", depth: 2, kind: "feed", id: feed.id, muted: site.muted, alert: fails.length ? alertText(fails, false) : "" });
        });
      }
    });
  });
  sections.push(groups);

  const topics = { header: "Topics", action: { popover: "topic-popover", icon: "i-list-add", title: "New Topic…", id: "new-topic-button" }, rows: [] };
  TOPICS.forEach((t) => topics.rows.push({ scope: `t:${t.id}`, label: t.name, icon: "i-topic", depth: 0, kind: "topic", id: t.id, muted: t.muted }));
  sections.push(topics);
  return sections;
}

function treeRowMarkup(row) {
  const selected = row.scope === state.scope;
  const lead = row.favicon ? favicon(row.favicon) : icon(row.icon);
  const expander = row.expandable
    ? `<svg class="icon expander" aria-hidden="true" data-expand="${row.id}"><use href="#i-pan-end"/></svg>`
    : '<span class="expander" aria-hidden="true"></span>';
  // A feed that fails shows the warning instead of its count. A closed site
  // shows both while some of its feeds still work.
  let suffix = "";
  if (row.alert) suffix = `<span class="alert" id="alert-${row.id}" title="${esc(row.alert)}" aria-label="${esc(row.alert)}">${icon("i-dialog-warning")}</span>`;
  if (row.muted) {
    if (!row.alert && row.kind !== "feed") suffix = `<span class="muted-icon" title="Muted" aria-label="Muted">${icon("i-audio-volume-muted")}</span>`;
  } else if (!row.alert || row.healthy) {
    const count = newCount(row.scope);
    if (count > 0) suffix += `<span class="count">${count}</span>`;
  }
  const classes = ["sidebar-row", "tree-row", row.kind || "", row.muted ? "muted" : ""].filter(Boolean).join(" ");
  const expanded = row.expandable ? ` aria-expanded="${row.expanded}"` : "";
  return `<button class="${classes}" style="--depth: ${row.depth}" role="treeitem" aria-level="${row.depth + 1}" data-scope="${esc(row.scope)}" aria-selected="${selected}" tabindex="${selected ? 0 : -1}"${expanded}>${expander}${lead}<span class="label">${esc(row.label)}</span>${suffix}</button>`;
}

function renderSections() {
  const html = treeSections().map((section) => {
    let head = "";
    if (section.header) {
      const a = section.action;
      const attrs = a.popover ? ` data-popover="${a.popover}" aria-haspopup="dialog" aria-expanded="false"` : ` data-command="${a.command}"`;
      const button = `<button class="button flat image small"${a.id ? ` id="${a.id}"` : ""}${attrs} title="${esc(a.title)}" aria-label="${esc(a.title)}">${icon(a.icon)}</button>`;
      head = `<div class="sidebar-header"><span>${esc(section.header)}</span>${button}</div>`;
    }
    const rows = section.rows.map(treeRowMarkup).join("");
    return `<div class="sidebar-section" role="group"${section.header ? ` aria-label="${esc(section.header)}"` : ""}>${head}<div class="sidebar-items">${rows}</div></div>`;
  }).join("");
  const active = document.activeElement;
  const focused = active && active.closest && active.closest("#sections .tree-row");
  $("sections").innerHTML = html;
  if (focused) focusTreeRow(focused.dataset.scope);
  renderStatus();
}

function treeRows() { return [...document.querySelectorAll("#sections .tree-row")]; }

function focusTreeRow(scope) {
  const row = treeRows().find((r) => r.dataset.scope === scope);
  if (!row) return;
  treeRows().forEach((r) => { r.tabIndex = r === row ? 0 : -1; });
  row.focus({ preventScroll: true });
  const box = $("sections-scroll");
  const r = row.getBoundingClientRect();
  const b = box.getBoundingClientRect();
  if (r.top < b.top) box.scrollTop += r.top - b.top - 6;
  else if (r.bottom > b.bottom) box.scrollTop += r.bottom - b.bottom + 6;
}

function toggleExpanded(id) {
  if (state.expanded.has(id)) state.expanded.delete(id); else state.expanded.add(id);
  renderSections();
}

/* The arrow keys of the tree: Up, Down, Home and End move between the rows
   (and open the scope when the list is beside them); Right opens a row, then
   goes to its first child; Left closes it, then goes to its parent. */
function treeKey(event) {
  const row = event.target.closest && event.target.closest("#sections .tree-row");
  if (!row) return false;
  const rows = treeRows();
  const index = rows.indexOf(row);
  const level = Number(row.getAttribute("aria-level"));
  const open = row.getAttribute("aria-expanded");
  const go = (target) => {
    if (!target) return;
    if (!narrow()) selectScope(target.dataset.scope, { keepSidebar: true });
    focusTreeRow(target.dataset.scope);
  };
  const toggle = () => toggleExpanded(row.querySelector("[data-expand]").dataset.expand);
  switch (event.key) {
    case "ArrowDown": go(rows[index + 1]); break;
    case "ArrowUp": go(rows[index - 1]); break;
    case "Home": go(rows[0]); break;
    case "End": go(rows[rows.length - 1]); break;
    case "ArrowRight":
      if (open === "false") toggle();
      else if (open === "true") go(rows[index + 1]);
      break;
    case "ArrowLeft":
      if (open === "true") toggle();
      else go(rows.slice(0, index).reverse().find((r) => Number(r.getAttribute("aria-level")) < level));
      break;
    default: return false;
  }
  $("shell").classList.add("keyboard");
  return true;
}

/* The sidebar's bottom bar. */
function renderStatus() {
  let text;
  let detail;
  let detailClass = "dimmed";
  let tail = `<button class="button flat image" id="sync-button" data-command="sync" title="Sync Now (Ctrl+R)" aria-label="Sync Now">${icon("i-view-refresh")}</button>`;
  const errors = Object.keys(SITES).flatMap(alerts).length;
  if (state.empty) {
    text = "No subscriptions";
    detail = "Add a site, or import an OPML file";
    tail = "";
  } else if (state.updating) {
    text = "Updating…";
    detail = `5 of ${siteCount()} subscriptions`;
    tail = '<span class="spinner" role="progressbar" aria-label="Updating"></span>';
  } else if (errors) {
    text = `Updated ${state.updated}`;
    detail = `${plural(errors, "feed", "feeds")} could not be updated`;
    detailClass = "warning";
  } else {
    text = `Updated ${state.updated}`;
    detail = plural(siteCount(), "subscription", "subscriptions");
    if (state.offline) tail = tail.replace("<button ", "<button disabled ");
  }
  $("sidebar-status").innerHTML = `<div class="text"><span>${esc(text)}</span><span class="${detailClass}">${esc(detail)}</span></div>${tail}`;
}

/* ===========================================================================
 * The list: the scope header, then the items by day (or by site).
 * ======================================================================== */

function scopeHeaderMarkup() {
  const { kind, id } = parseScope(state.scope);
  let iconHtml;
  let title = scopeLabel(state.scope);
  let link = "";
  let description = "";
  let meta = `Updated ${state.updated}`;
  let metaClass = "";
  let action = "";
  const manageButton = (target, label, name) => `<button class="button flat image scope-action" id="scope-action" data-manage="${esc(target)}" title="${label}" aria-label="${label}">${icon(name)}</button>`;

  if (kind === "all") {
    iconHtml = `<span class="scope-tile" aria-hidden="true">${icon("i-application-rss+xml")}</span>`;
    link = `<span class="scope-link dimmed">${plural(siteCount(), "subscription", "subscriptions")}</span>`;
    const muted = Object.keys(SITES).filter((s) => SITES[s].muted).map((s) => SITES[s].name);
    description = `New items from every site you follow${muted.length ? `, except ${listJoin(muted)}, which is muted` : ""}.`;
  } else if (kind === "g") {
    const sites = sitesIn(id);
    iconHtml = `<span class="scope-tile" aria-hidden="true">${icon("i-folder")}</span>`;
    link = `<span class="scope-link dimmed">${plural(sites.length, "site", "sites")}</span>`;
    description = `${listJoin(sites.map((s) => SITES[s].name + (SITES[s].muted ? " (muted)" : "")))}.`;
    action = manageButton("root", "Manage Subscriptions…", "i-sliders");
  } else if (kind === "s" || kind === "f") {
    const sid = kind === "s" ? id : feedOwner(id);
    const site = SITES[sid];
    iconHtml = favicon(sid, "xl");
    link = kind === "s"
      ? `<span class="scope-link"><a href="#" data-command="open-site">${esc(site.host)}</a></span>`
      : `<span class="scope-link dimmed">A feed of ${esc(site.name)}</span>`;
    description = site.description;
    meta = `Updated ${state.updated}, checks ${frequencyText(site.every)}`;
    const failing = alerts(sid).filter((f) => kind === "s" || f.id === id);
    if (failing.length) {
      const [{ name, error }] = failing;
      metaClass = " warning";
      meta = failing.length > 1 ? `${listJoin(failing.map((f) => f.name))} could not update.`
        : `${name && kind === "s" ? `${name}: ` : ""}${error.detail} Last update on ${error.last}.`;
    } else if (site.muted) meta = `Muted: its items stay out of All Items and ${groupName(site.group)}.`;
    action = manageButton(sid, "Edit Subscription…", "i-document-edit");
  } else if (kind === "t") {
    const topic = topicById(id);
    iconHtml = `<span class="scope-tile" aria-hidden="true">${icon("i-topic")}</span>`;
    link = `<span class="scope-link dimmed">${esc(topic.words.join(", "))}</span>`;
    description = topic.muted
      ? "Muted: items that mention these words stay out of All Items and the groups."
      : "Items from every site that mention any of these words.";
    meta = "";
    action = `<button class="button flat image scope-action" id="scope-action" data-command="edit-topic" title="Edit Topic…" aria-label="Edit Topic…">${icon("i-document-edit")}</button>`;
  }
  return `<div class="scope-header" role="presentation">
    <div class="scope-icon">${iconHtml}</div>
    <div class="scope-title">${esc(title)}</div>
    ${link}${action}
    <p class="scope-description">${esc(description)}</p>
    ${meta ? `<div class="scope-meta${metaClass}">${esc(meta)}</div>` : ""}
  </div>`;
}

/* "+N sites": the other versions of a story. */
function alsoChip(others, id = "") {
  if (!others.length) return "";
  const icons = others.slice(0, 3).map((v) => favicon(v.site, "mini")).join("");
  const label = `Also on ${listJoin(others.map((v) => SITES[v.site].name))}`;
  return `<span class="chip also"${id ? ` id="${id}"` : ""} title="${esc(label)}" aria-label="${esc(label)}">${icons}+${plural(others.length, "site", "sites")}</span>`;
}

function rowMarkup(item) {
  const [first, ...others] = versions(item);
  const site = SITES[first.site];
  const selected = item.id === state.cursor;
  const seen = state.seen.has(item.id);
  const byline = first.author || (site.feeds ? feedName(first.feed) : "");
  const meta = `${favicon(first.site)}<span class="source">${esc(site.name)}</span>${byline ? `<span class="author">${esc(byline)}</span>` : ""}`;
  const thumb = item.art ? `<div class="thumbnail" aria-hidden="true">${art(item.art)}</div>` : "";
  const date = groupedBySite() && item.day !== 0 ? DAYS_SHORT[item.day] : first.time;
  const classes = ["item-row", "has-summary", thumb ? "" : "no-thumb", seen ? "seen" : "", selected ? "cursor" : ""].filter(Boolean).join(" ");
  return `<div class="${classes}" role="option" tabindex="${selected ? 0 : -1}" data-item="${item.id}" aria-selected="${selected}">
    <div class="item-meta">${meta}</div>
    <div class="item-title">${esc(first.title)}</div>
    <div class="item-summary">${esc(item.dek)}</div>
    ${thumb}
    <div class="item-footer"><span class="time">${item.minutes} min</span>${alsoChip(others, `also-${item.id}`)}<span class="spacer"></span><span class="date">${esc(date)}</span></div>
  </div>`;
}

function statusPage({ icon: iconName, title, description, primary, secondary }, quiet = false) {
  const actions = primary || secondary
    ? `<div class="status-actions">${primary ? `<button class="button pill suggested" data-command="${primary.command}">${esc(primary.label)}</button>` : ""}${secondary ? `<button class="button flat link-like" data-command="${secondary.command}">${esc(secondary.label)}</button>` : ""}</div>` : "";
  return `<div class="status-page${quiet ? " quiet" : " compact"}">
    <svg class="icon status-icon" aria-hidden="true"><use href="#${iconName}"/></svg>
    <div class="status-text"><h2 class="status-title">${esc(title)}</h2>${description ? `<p class="status-description">${esc(description)}</p>` : ""}</div>
    ${actions}
  </div>`;
}

function renderList() {
  const items = visibleItems();
  const label = scopeLabel(state.scope);
  const fresh = newCount(state.scope);
  const total = scopeItems().length;
  $("list-title").textContent = state.empty ? "Discover" : (state.query ? "Search Results" : label);
  if (state.empty) $("list-subtitle").textContent = "";
  else if (state.query) $("list-subtitle").textContent = items.length ? plural(items.length, "item", "items") : "No items";
  else $("list-subtitle").textContent = fresh ? `${fresh} new` : plural(total, "item", "items");
  $("search-input").placeholder = `Search ${label}`;
  $("group-by-site-item").setAttribute("aria-checked", String(groupedBySite()));
  $("group-by-site-item").disabled = !canGroupBySite();

  // A failing subscription keeps a banner over its list while it lasts.
  const { kind, id } = parseScope(state.scope);
  const sid = kind === "s" ? id : kind === "f" ? feedOwner(id) : null;
  const failing = sid ? alerts(sid).filter((f) => kind === "s" || f.id === id) : [];
  $("error-banner").classList.toggle("open", failing.length > 0 && !state.empty);
  if (failing.length) $("error-banner-title").textContent = alertText(failing, kind === "s");
  $("error-banner-button").dataset.manage = sid || "";

  const list = $("list");
  if (state.empty) {
    list.innerHTML = statusPage({
      icon: "i-application-rss+xml", title: "No Subscriptions Yet", description: "Paste the address of a site you like, and Lectern finds its feed.",
      primary: { label: "Add a Subscription…", command: "add" }, secondary: { label: "Import OPML…", command: "import" },
    });
    return;
  }
  let html = scopeHeaderMarkup();
  if (!items.length) {
    const page = state.query
      ? { icon: "i-edit-find", title: "No Results Found", description: `Try a different search, or look in another section.` }
      : { icon: "i-object-select", title: "No Items Left", description: state.scope === "all" ? "New items appear here when your sites publish." : `New items from ${label} appear here.` };
    list.innerHTML = html + statusPage(page);
    return;
  }
  let last = null;
  items.forEach((item) => {
    const { site } = lead(item);
    if (groupedBySite()) {
      if (site !== last) {
        const count = items.filter((i) => lead(i).site === site && !state.seen.has(i.id)).length || "";
        html += `<div class="list-header site" role="presentation">${favicon(site)}<span class="name">${esc(SITES[site].name)}</span><span class="count">${count}</span></div>`;
        last = site;
      }
    } else if (item.day !== last) {
      html += `<div class="list-header" role="presentation">${esc(DAYS[item.day])}</div>`;
      last = item.day;
    }
    html += rowMarkup(item);
  });
  html += '<div class="list-end" role="presentation">Items you don\'t save leave after 7 days.<br>Change this in Preferences.</div>';
  list.innerHTML = html;
}

/* ===========================================================================
 * The preview: the reader pane, with what the feed published.
 * ======================================================================== */

function actionButtons(suffix, withOpen) {
  const buttons = [
    { id: "save", icon: "i-user-bookmarks", title: "Save to To Read", accel: "S" },
    { id: "dismiss", icon: "i-object-select", title: "Dismiss Item", accel: "X" },
  ];
  if (withOpen) buttons.push({ id: "open", icon: "i-adw-external-link", title: "Open in Browser", accel: "Ctrl+O" });
  return buttons.map((b) => `<button class="button image" id="action-${b.id}${suffix}" data-action="${b.id}" title="${b.title} (${b.accel})" aria-label="${b.title}">${icon(b.icon)}</button>`).join("");
}

function renderPreview() {
  const item = cursorItem();
  const preview = $("preview");
  $("preview-actions").innerHTML = item ? actionButtons("", false) : "";
  $("preview-bottom-actions").innerHTML = item ? actionButtons("-bottom", true) : "";
  $("preview-bottom-actions").hidden = !item;
  $("open-button").hidden = !item;
  $("more-button").hidden = !item;
  $("preview-scroll").scrollTop = 0;
  $("reader-pane").classList.remove("undershoot-top");

  if (!item) {
    $("preview-title").textContent = "Lectern";
    $("preview-subtitle").textContent = "";
    preview.innerHTML = statusPage({ icon: "i-compass", title: "No Item Open", description: state.empty ? "" : "Choose an item from the list to preview it." }, true);
    return;
  }

  // A story found on several sites: the scope's version, or another one.
  const all = versions(item);
  const shown = all[Math.min(state.version, all.length - 1)];
  const site = SITES[shown.site];
  $("preview-title").textContent = shown.title;
  $("preview-subtitle").textContent = site.name;

  const author = shown.author ? `<span class="author">${esc(shown.author)}</span>` : "";
  const when = `${DAYS[item.day]}, ${shown.time}`;
  const image = item.art ? `<figure class="reader-lead">${art(item.art)}</figure>` : "";
  const body = item.body.map((p) => `<p>${esc(p)}</p>`).join("");
  const note = item.full
    ? "The feed publishes the whole text. Save it to keep it in To Read, with its images, for reading offline."
    : "The feed publishes only this excerpt. Save it to download the whole article to To Read, for reading offline.";

  let also = "";
  if (all.length > 1) {
    const others = all.map((v, i) => ({ ...v, index: i })).filter((v) => all[v.index] !== shown);
    const rows = others.map((v) => `<button class="row activatable" data-version="${v.index}">${favicon(v.site, "large")}<div class="row-text"><span class="row-title">${esc(v.title)}</span><span class="row-subtitle">${esc(SITES[v.site].name)}, ${esc(v.time)}</span></div>${icon("i-go-next", "icon arrow")}</button>`).join("");
    also = `<section class="also-section" id="also-section" aria-label="Other versions">
      <h2>Also on ${plural(all.length - 1, "Site", "Sites")}</h2>
      <p>The same story, from other sites you follow. Lectern lists it once: Dismiss Item removes every version, and Save to To Read keeps the one you are reading.</p>
      <div class="boxed-list">${rows}</div>
    </section>`;
  }

  preview.innerHTML = `<article class="reader-page" lang="en">
    <div class="reader-source">${favicon(shown.site, "large")}<span>${esc(site.name)}</span></div>
    <h1 class="reader-title">${esc(shown.title)}</h1>
    <p class="reader-dek">${esc(item.dek)}</p>
    <div class="reader-byline">${author}<span class="dim">${esc(when)}</span><span class="dim">${item.minutes} min read</span>${alsoChip(all.filter((v) => v !== shown))}</div>
    ${image}
    <div class="reader-body">${body}</div>
    <div class="preview-note">
      <p>${esc(note)}</p>
      <div class="actions"><button class="button" data-action="save">Save to To Read</button><button class="button flat link-like" data-action="open">Open in Browser</button></div>
    </div>
    ${also}
  </article>`;
}

function renderMoreMenu() {
  const item = cursorItem();
  const site = item ? SITES[shownVersion(item).site] : null;
  const entries = [
    ["Open in Browser", "Ctrl+O", "open"], ["Copy Link", "Ctrl+L", "copy"], "-",
    [site && site.muted ? "Unmute Site" : "Mute Site", "", "mute-site"], ["Edit Subscription…", "", "edit-subscription"],
  ];
  $("more-menu-items").innerHTML = menuMarkup(entries);
}

function menuMarkup(entries) {
  return entries.map((e) => e === "-" ? '<div class="menu-separator"></div>'
    : `<button class="menu-item${e[3] ? ` ${e[3]}` : ""}" role="menuitem" data-command="${e[2]}"><span class="label">${esc(e[0])}</span>${e[1] ? `<span class="accel">${esc(e[1])}</span>` : ""}</button>`).join("");
}

/* ===========================================================================
 * Rendering everything.
 * ======================================================================== */

function render() {
  if (state.cursor && !cursorItem()) placeCursor();
  renderSections();
  renderList();
  renderPreview();
  renderMoreMenu();
  $("offline-banner").classList.toggle("open", state.offline);
  document.querySelector("#main-menu [data-command='sync']").disabled = state.offline;
  const mocks = { empty: state.empty, offline: state.offline, fail: !!feedById("wire-opinion").error };
  document.querySelectorAll("[data-mock]").forEach((b) => b.setAttribute("aria-checked", String(mocks[b.dataset.mock])));
  if (state.manage.open) renderManage();
}

/* Scrolls only the list (scrollIntoView would also scroll the window, which
   holds the narrow pages side by side). */
function scrollCursorIntoView() {
  const row = document.querySelector(`.item-row[data-item="${state.cursor}"]`);
  if (!row) return row;
  const box = $("list-scroll");
  const r = row.getBoundingClientRect();
  const b = box.getBoundingClientRect();
  if (r.top < b.top) box.scrollTop += r.top - b.top - 6;
  else if (r.bottom > b.bottom) box.scrollTop += r.bottom - b.bottom + 6;
  return row;
}

/* ===========================================================================
 * Navigation and triage.
 * ======================================================================== */

/* The cursor is the item the preview shows. An item becomes seen by the
   user's hand only: moving to it (J, K, the arrows, a click), reading on
   from where the app put the cursor (Space), or moving on from there with J
   or K. Opening a scope, the cursor's next stop after S, X or Shift+X, and
   Undo never make an item seen, and neither does J in the narrow list,
   where the preview is another page. */
function see(id) {
  state.seen.add(id);
  state.marked.delete(id);
}

function setCursor(id, { byUser = false, open = false, focus = false } = {}) {
  state.cursor = id;
  state.version = 0;
  if (id && byUser) see(id);
  renderSections();
  renderList();
  renderPreview();
  renderMoreMenu();
  const row = scrollCursorIntoView();
  if (focus && row) row.focus({ preventScroll: true });
  if (open && id) Mockup.shell.showContent(true);
}

/* Where the app puts the cursor: the first new item, or the first one. */
function placeCursor() {
  const items = visibleItems();
  const first = items.find((item) => !state.seen.has(item.id)) || items[0];
  state.cursor = first ? first.id : null;
  state.version = 0;
}

function selectScope(scope, { reveal = false, keepSidebar = false } = {}) {
  if (!scopeExists(scope)) return;
  state.scope = scope;
  state.query = "";
  $("search-input").value = "";
  if (reveal) {
    const { kind, id } = parseScope(scope);
    const sid = kind === "s" ? id : kind === "f" ? feedOwner(id) : null;
    if (sid) state.expanded.add(SITES[sid].group);
    if (kind === "f") state.expanded.add(sid);
  }
  $("list-scroll").scrollTop = 0;
  placeCursor();
  setCursor(state.cursor);
  if (narrow()) Mockup.shell.showItems(true);
  else if (Mockup.media.medium.matches && !keepSidebar) Mockup.shell.setSidebar(false);
}

/* Narrow, with the list page on screen: nothing shows the item itself. */
function inNarrowList() {
  return narrow() && !$("shell").classList.contains("show-content");
}

function moveCursor(step) {
  const items = visibleItems();
  if (!items.length) return;
  const index = items.findIndex((item) => item.id === state.cursor);
  const row = document.querySelector(`.item-row[data-item="${state.cursor}"]`);
  // The first J of the narrow list only shows where the cursor is.
  if (inNarrowList() && row && document.activeElement !== row) return setCursor(state.cursor, { focus: true });
  moveCursorTo(index < 0 ? 0 : Math.min(items.length - 1, Math.max(0, index + step)));
}

/* To an item by its place in the list; -1 is the last one. */
function moveCursorTo(index) {
  const items = visibleItems();
  const next = items[index < 0 ? items.length - 1 : index];
  if (!next) return;
  const hidden = inNarrowList();
  if (!hidden && cursorItem()) see(state.cursor);
  if (next.id === state.cursor && !hidden) {
    renderSections();
    renderList();
    return;
  }
  setCursor(next.id, { byUser: !hidden, focus: hidden });
}

/* Shift+J and Shift+K: the next or previous site (or feed, in an open
   site) with new items, opening its group if it is closed. Muted sites are
   skipped. */
function moveScope(step) {
  const leaves = [];
  [...GROUPS.map((g) => g.id), "none"].forEach((gid) => sitesIn(gid).filter((sid) => !SITES[sid].muted).forEach((sid) => {
    const feeds = followedFeeds(sid);
    if (feeds.length > 1 && state.expanded.has(sid)) feeds.forEach((f) => leaves.push(`f:${f.id}`));
    else leaves.push(`s:${sid}`);
  }));
  const index = leaves.indexOf(state.scope);
  for (let i = index + step; i >= 0 && i < leaves.length; i += step) {
    if (newCount(leaves[i]) > 0) return selectScope(leaves[i], { reveal: true });
  }
}

/* Undo. Each entry reverts its own action and nothing else; one of triage
   also remembers the item that comes back under the cursor. */
function pushUndo(revert, item = null) {
  state.undo.push({ revert, item, scope: state.scope, dialog: state.manage.open });
  if (state.undo.length > 100) state.undo.shift();
}

/* The last action, or the one of the toast whose Undo was pressed. While
   Manage Subscriptions is open, Undo reaches only what was done there. */
function undo(entry = state.undo[state.undo.length - 1]) {
  const index = state.undo.indexOf(entry);
  if (index < 0 || (state.manage.open && !entry.dialog)) return;
  state.undo.splice(index, 1);
  entry.revert();
  const overlay = document.querySelector(".toast-overlay");
  if (overlay) overlay.replaceChildren();
  if (entry.item) state.scope = entry.scope;
  if (!scopeExists(state.scope)) state.scope = scopeExists(entry.scope) ? entry.scope : "all";
  if (entry.item) {
    state.cursor = entry.item;
    if (!cursorItem()) { state.query = ""; $("search-input").value = ""; }
    state.version = 0;
    if (inNarrowList()) Mockup.shell.showItems(true);
  } else if (!state.cursor) {
    placeCursor();
  }
  render();
  const row = scrollCursorIntoView();
  if (row && entry.item && inNarrowList()) row.focus({ preventScroll: true });
}

/* Toasts go to the window, or to the dialog while it is open (each has its
   own AdwToastOverlay). */
function toast(title, { undoable = true, sticky = false } = {}) {
  const host = state.manage.open ? $("manage-dialog") : $("shell");
  let overlay = document.querySelector(".toast-overlay");
  if (!overlay) {
    overlay = document.createElement("div");
    overlay.className = "toast-overlay";
  }
  if (overlay.parentElement !== host) host.append(overlay);
  const entry = state.undo[state.undo.length - 1];
  Mockup.toast(title, { ...(undoable ? { action: "Undo", onAction: () => undo(entry) } : {}), sticky });
}

/* Items leave the list; the cursor goes to the one after it, or before. */
function leave(items, kind, anchor) {
  const before = visibleItems();
  const index = before.indexOf(anchor);
  const seen = new Set(items.filter((item) => state.seen.has(item.id)).map((item) => item.id));
  items.forEach((item) => { state.gone.set(item.id, kind); see(item.id); });
  pushUndo(() => items.forEach((item) => {
    state.gone.delete(item.id);
    if (!seen.has(item.id)) state.seen.delete(item.id);
  }), anchor.id);
  const rest = before.filter((item) => !items.includes(item));
  const next = rest.find((item) => before.indexOf(item) >= index) || rest[rest.length - 1];
  setCursor(next ? next.id : null, { focus: inNarrowList() });
}

/* S and X. */
function triage(kind) {
  const item = cursorItem();
  if (!item) return;
  const sites = versions(item).length;
  leave([item], kind, item);
  toast(kind === "saved" ? "Saved to To Read" : (sites > 1 ? `Story dismissed from ${sites} sites` : "Item dismissed"));
}

/* Shift+X: every seen item the list shows leaves at once. One the app put
   under the cursor is still new, and stays. */
function dismissSeen() {
  const seen = visibleItems().filter((item) => state.seen.has(item.id));
  if (!seen.length) {
    toast("No seen items to dismiss", { undoable: false });
    return;
  }
  const current = cursorItem();
  leave(seen, "dismissed", seen.includes(current) ? current : seen[0]);
  if (current && !seen.includes(current)) setCursor(current.id);
  toast(`${plural(seen.length, "seen item", "seen items")} dismissed`);
}

function markAllSeen(scope) {
  const items = scopeItems(scope).filter((item) => !state.seen.has(item.id));
  if (!items.length) return;
  items.forEach((item) => { state.seen.add(item.id); state.marked.add(item.id); });
  pushUndo(() => items.forEach((item) => {
    if (state.marked.delete(item.id)) state.seen.delete(item.id);
  }));
  render();
  toast(`${plural(items.length, "item", "items")} marked as seen`);
}

/* Space: narrow, it opens the preview page; when the preview is on screen,
   it reads on, a page at a time, and past the end moves to the next item. */
function space(back) {
  const shell = $("shell");
  if (narrow() && !shell.classList.contains("show-content")) {
    if (cursorItem()) setCursor(state.cursor, { byUser: true, open: true });
    return;
  }
  if (!back && cursorItem() && !state.seen.has(state.cursor)) {
    see(state.cursor);
    renderSections();
    renderList();
  }
  const el = $("preview-scroll");
  const page = el.clientHeight * 0.85;
  if (back) {
    el.scrollBy({ top: -page });
  } else if (el.scrollTop + el.clientHeight >= el.scrollHeight - 2) {
    moveCursor(1);
  } else {
    el.scrollBy({ top: page });
  }
}

function toggleSearch(open) {
  const bar = $("search-bar");
  const shown = open === undefined ? !bar.classList.contains("open") : open;
  bar.classList.toggle("open", shown);
  $("search-button").setAttribute("aria-pressed", String(shown));
  if (shown) {
    $("search-input").focus();
  } else {
    search("");
    $("search-input").value = "";
  }
}

/* The cursor goes to the first result, so a key never acts on an item the
   results leave out. Leaving the search keeps the cursor where it is. */
function search(text) {
  state.query = text;
  if (text.trim()) {
    const first = visibleItems()[0];
    state.cursor = first ? first.id : null;
    state.version = 0;
  } else if (!cursorItem()) {
    placeCursor();
  }
  render();
  scrollCursorIntoView();
}

function syncNow() {
  if (state.updating || state.offline) return;
  state.updating = true;
  renderStatus();
  window.setTimeout(() => {
    state.updating = false;
    state.updated = "just now";
    render();
  }, 1600);
}

function toggleMuteSite(sid) {
  const site = SITES[sid];
  site.muted = !site.muted;
  pushUndo(() => { site.muted = !site.muted; });
  render();
  toast(site.muted ? `${site.name} muted` : `${site.name} unmuted`);
}

/* ===========================================================================
 * The context menu of a tree row (secondary click, long press, Menu key).
 * ======================================================================== */

function contextEntries(scope) {
  const { kind, id } = parseScope(scope);
  const seen = ["Mark All as Seen", "", "mark-seen"];
  if (kind === "g") return [seen, "-", ["Rename Group…", "", "rename-group-context"], ["Manage Subscriptions…", "", "manage"]];
  if (kind === "s") {
    return [seen, ["Sync Site", "", "sync"], "-",
      [SITES[id].muted ? "Unmute Site" : "Mute Site", "", "mute-context"], ["Edit Subscription…", "", "edit-context"], ["Open Website", "", "open-site"]];
  }
  if (kind === "f") return [seen, "-", ["Edit Subscription…", "", "edit-context"]];
  if (kind === "t") {
    return [seen, "-", ["Edit Topic…", "", "edit-topic"], [topicById(id).muted ? "Unmute Topic" : "Mute Topic", "", "mute-topic"], ["Delete Topic", "", "delete-topic", "destructive"]];
  }
  return [seen];
}

function openContextMenu(scope, x, y) {
  state.context = scope;
  $("context-menu-items").innerHTML = menuMarkup(contextEntries(scope));
  Mockup.openMenuAt($("context-menu"), x, y);
}

/* ===========================================================================
 * Add a Subscription (a popover from the list's header).
 * ======================================================================== */

let addTimer = 0;

function hostOf(text) {
  return text.trim().replace(/^https?:\/\//, "").replace(/\/.*$/, "") || "tidewater.example";
}

function renderAdd() {
  const add = state.add;
  const result = $("add-result");
  if (add.state === "searching") {
    result.innerHTML = `<div class="add-searching"><span class="spinner" aria-hidden="true"></span><span>Looking for feeds on ${esc(add.host)}…</span></div>`;
  } else if (add.state === "found") {
    const feeds = FOUND.feeds.map((f) => {
      const on = add.feeds[f.id] !== undefined ? add.feeds[f.id] : f.on;
      return `<button class="check-row" role="checkbox" aria-checked="${on}" data-add-feed="${f.id}"><span class="check" aria-hidden="true"></span><span class="text"><span>${esc(f.name)}</span><span class="detail">${esc(add.host + f.path)}</span></span></button>`;
    }).join("");
    result.innerHTML = `<div class="add-site"><span class="favicon xl" style="--tile: ${FOUND.tile}" aria-hidden="true">T</span><span class="text"><span class="name">${esc(FOUND.name)}</span><span class="detail">${FOUND.feeds.length} feeds on ${esc(add.host)}</span></span></div>
      <div class="add-feeds" role="group" aria-label="Feeds">${feeds}</div>
      <div class="add-group"><span class="label">Group</span><button class="button dropdown" id="add-group-button" data-choice="add-group" aria-haspopup="menu"><span>${esc(groupName(add.group))}</span>${icon("i-pan-down")}</button></div>
      <div class="actions"><button class="button suggested" id="add-confirm">Subscribe</button></div>`;
  } else if (add.state === "missing") {
    result.innerHTML = `<div class="add-missing">
      <div class="title">${icon("i-dialog-warning")}<span>No Feed Found</span></div>
      <p>${esc(add.host)} does not publish a feed, so Lectern cannot follow it.</p>
      <p class="dimmed">RSS-Bridge can make a feed for many sites. Run it on your computer or server, then paste the address it gives you here.</p>
    </div>`;
  } else {
    result.innerHTML = '<p class="hint">Lectern finds the site\'s feeds by itself. Paste the address of a feed, or of an RSS-Bridge feed, to add it directly.</p>';
  }
}

/* A new subscription starts in the group on screen, or else in the first. */
function prepareAdd() {
  const { kind, id } = parseScope(state.scope);
  const site = kind === "s" ? id : kind === "f" ? feedOwner(id) : null;
  if (!state.add.group || state.add.state !== "found") {
    state.add.group = kind === "g" ? id : site ? SITES[site].group : (GROUPS[0] ? GROUPS[0].id : "none");
  }
  renderAdd();
}

function lookUp(text) {
  window.clearTimeout(addTimer);
  if (!text.trim() || !text.includes(".")) {
    state.add.state = "idle";
    renderAdd();
    return;
  }
  state.add.host = hostOf(text);
  state.add.state = "searching";
  state.add.feeds = {};
  renderAdd();
  addTimer = window.setTimeout(() => {
    state.add.state = /nofeed|missing|plain/.test(text) ? "missing" : "found";
    renderAdd();
  }, 900);
}

function subscribe() {
  const id = "tidewater";
  Mockup.closePopovers();
  if (SITES[id]) return selectScope(`s:${id}`, { reveal: true });
  const feeds = FOUND.feeds.map((f) => ({ ...f, on: state.add.feeds[f.id] !== undefined ? state.add.feeds[f.id] : f.on }));
  SITES[id] = { name: FOUND.name, tile: FOUND.tile, group: state.add.group, host: state.add.host, every: DEFAULT_FREQUENCY, description: FOUND.description, feeds };
  const items = [
    { id: "n1", site: id, feed: "tide-articles", day: 0, time: "9:50", minutes: 5, art: "tide", title: "The Spring Tides Arrive Early", dek: "Higher water than usual this weekend: the causeway closes for two hours each morning.", body: ["Check the tide table before you cross, and leave the car on the high side."] },
    { id: "n2", site: id, feed: "tide-tables", day: 0, time: "6:00", minutes: 1, title: "Tide Table for the Week", dek: "High and low water at the harbor, the bar and the old ferry steps.", body: ["High water on Saturday at 7:12 and 19:40."] },
  ];
  ITEMS.unshift(...items);
  $("add-url").value = "";
  state.add = { state: "idle", host: "", group: "", feeds: {} };
  renderAdd();
  pushUndo(() => {
    delete SITES[id];
    items.forEach((item) => ITEMS.splice(ITEMS.indexOf(item), 1));
  });
  // In the window the new site opens; the dialog stays where it is.
  if (state.manage.open) render(); else selectScope(`s:${id}`, { reveal: true });
  toast(`Subscribed to ${FOUND.name}`);
}

/* ===========================================================================
 * Topics: New Topic and Edit Topic (one popover).
 * ======================================================================== */

function prepareTopicPopover(topic) {
  state.topicEdit = topic ? topic.id : null;
  $("topic-heading").textContent = topic ? "Edit Topic" : "New Topic";
  $("topic-confirm").textContent = topic ? "Save" : "Create";
  $("topic-popover").setAttribute("aria-label", topic ? "Edit Topic" : "New Topic");
  $("topic-name").value = topic ? topic.name : "";
  $("topic-words").value = topic ? topic.words.join(", ") : "";
  $("topic-suggestions").innerHTML = SUGGESTIONS.map((s, i) => `<button class="chip large button" data-suggestion="${i}">${esc(s.name)}</button>`).join("");
}

function saveTopic() {
  const name = $("topic-name").value.trim();
  const words = $("topic-words").value.split(",").map((w) => w.trim().toLowerCase()).filter(Boolean);
  if (!name || !words.length) return;
  Mockup.closePopovers();
  if (state.topicEdit) {
    const topic = topicById(state.topicEdit);
    const before = { name: topic.name, words: topic.words };
    Object.assign(topic, { name, words });
    pushUndo(() => Object.assign(topic, before));
    render();
    toast("Topic saved");
    return;
  }
  const id = `topic-${TOPICS.length + 1}`;
  TOPICS.push({ id, name, words });
  pushUndo(() => TOPICS.splice(TOPICS.findIndex((t) => t.id === id), 1));
  selectScope(`t:${id}`);
  toast(`Topic ${name} created`);
}

/* ===========================================================================
 * Manage Subscriptions: an AdwDialog with an AdwNavigationView of two
 * pages, the subscriptions by group and one site's page.
 * ======================================================================== */

function openManage(page = "root") {
  state.manage.open = true;
  showSite(page);
  Mockup.closePopovers();
  $("manage-host").hidden = false;
  const overlay = document.querySelector(".toast-overlay");
  if (overlay) overlay.replaceChildren();
  renderManage();
}

function closeManage() {
  state.manage = { open: false, page: "root", query: "", search: false, edit: null, feeds: new Set() };
  $("manage-host").hidden = true;
  const overlay = document.querySelector(".toast-overlay");
  if (overlay) { overlay.replaceChildren(); $("shell").append(overlay); }
  render();
}

function closeButton() {
  return `<span class="window-controls"><button class="window-button" data-command="close-manage" title="Close${state.manage.page === "root" ? " (Esc)" : ""}" aria-label="Close">${icon("i-window-close")}</button></span>`;
}

function siteSubtitle(sid) {
  const site = SITES[sid];
  const failing = failures(sid);
  if (failing.length) return `<span class="row-subtitle warning">${esc(alertText(failing))}</span>`;
  if (site.muted) return `<span class="row-subtitle muted">${icon("i-audio-volume-muted")}Muted, ${esc(frequencyText(site.every))}</span>`;
  const feeds = site.feeds ? `${plural(followedFeeds(sid).length, "feed", "feeds")}, ` : "";
  return `<span class="row-subtitle">${esc(capitalize(feeds + frequencyText(site.every)))}</span>`;
}

function manageRootMarkup() {
  const q = state.manage.query.trim().toLowerCase();
  const groupIds = GROUPS.map((g) => g.id);
  if (sitesIn("none").length) groupIds.push("none");
  let any = false;
  const groups = groupIds.map((gid) => {
    const sites = sitesIn(gid).filter((sid) => !q || SITES[sid].name.toLowerCase().includes(q));
    if (q && !sites.length) return "";
    any = true;
    const rows = sites.map((sid) => `<div class="row activatable" role="button" tabindex="0" draggable="true" data-site-row="${sid}" aria-label="${esc(SITES[sid].name)}">
        <span class="drag-handle" title="Drag to Another Group">${icon("i-list-drag-handle")}</span>
        ${favicon(sid, "large")}
        <div class="row-text"><span class="row-title">${esc(SITES[sid].name)}</span>${siteSubtitle(sid)}</div>
        ${icon("i-go-next", "icon arrow")}
      </div>`).join("");
    const menu = gid === "none" ? "" : `<button class="button flat image" data-popover="group-menu" data-group-menu="${gid}" id="group-menu-${gid}" title="Group Options" aria-label="Group Options" aria-haspopup="menu" aria-expanded="false">${icon("i-view-more")}</button>`;
    return `<section class="preferences-group" data-group="${gid}">
      <div class="preferences-group-header"><div class="text"><h3 class="preferences-group-title">${esc(groupName(gid))}</h3><p class="preferences-group-description">${plural(sitesIn(gid).length, "site", "sites")}</p></div>${menu}</div>
      <div class="boxed-list" data-drop-group="${gid}">${rows || '<div class="row"><div class="row-text"><span class="row-subtitle">Drag sites here.</span></div></div>'}</div>
    </section>`;
  }).join("");
  const tail = q ? "" : `<section class="preferences-group"><div class="boxed-list"><button class="button-row" id="new-group-button" data-command="new-group">${icon("i-list-add")}New Group…</button></div></section>
    <section class="preferences-group">
      <div class="preferences-group-header"><div class="text"><h3 class="preferences-group-title">Import and Export</h3><p class="preferences-group-description">OPML files carry subscriptions between feed readers. The groups in a file become groups here.</p></div></div>
      <div class="boxed-list">
        <button class="row activatable" data-command="import"><div class="row-text"><span class="row-title">Import OPML…</span></div></button>
        <button class="row activatable" data-command="export"><div class="row-text"><span class="row-title">Export OPML…</span></div></button>
      </div>
    </section>`;
  return `<div class="toolbar-view" data-page="root">
    <header class="headerbar top-bar">
      <div class="start"><button class="button image" id="manage-add-button" data-popover="add-popover" title="Add a Subscription… (Ctrl+N)" aria-label="Add a Subscription…" aria-haspopup="dialog" aria-expanded="false">${icon("i-list-add")}</button></div>
      <div class="title window-title"><span class="title" id="manage-title">Manage Subscriptions</span><span class="subtitle">${plural(siteCount(), "subscription", "subscriptions")}</span></div>
      <div class="end"><button class="button image" id="manage-search-button" data-command="manage-search" title="Search (Ctrl+F)" aria-label="Search" aria-pressed="${state.manage.search}">${icon("i-edit-find")}</button>${closeButton()}</div>
    </header>
    <div class="search-bar top-bar${state.manage.search ? " open" : ""}"><label class="entry">${icon("i-system-search")}<input type="search" id="manage-search" placeholder="Search Subscriptions" aria-label="Search Subscriptions" value="${esc(state.manage.query)}"></label></div>
    <div class="toolbar-content scroll"><div class="preferences-page">${any ? groups : '<div class="no-results">No subscriptions match.</div>'}${tail}</div></div>
  </div>`;
}

/* A feed's address: an AdwEntryRow with its Apply button, and under it why
   the feed fails, or how the check of a new address is going. */
function addressRow(sid, feed) {
  const edit = state.manage.edit && state.manage.edit.id === feed.id ? state.manage.edit : null;
  const address = feedAddress(sid, feed);
  const text = edit ? edit.text : address;
  const checking = !!edit && edit.status === "checking";
  const failed = !!edit && edit.status === "failed";
  let note = "";
  if (checking) note = "Checking this address…";
  else if (failed) note = edit.reason;
  else if (feed.error) note = `${feed.error.detail} Find the feed’s new address on the site, then paste it here.`;
  const warn = !checking && (failed || feed.error) ? " warning" : "";
  const changed = !checking && text.trim() !== address ? " changed" : "";
  return `<label class="row entry-row address-row${warn}${changed}"><div class="row-text"><input type="url" value="${esc(text)}" data-address="${feed.id}" aria-label="Feed Address"${checking ? " readonly" : ""}><span class="row-subtitle">Feed Address</span></div>${checking ? '<span class="spinner" role="progressbar" aria-label="Checking"></span>' : icon("i-adw-entry-edit", "icon edit")}<button class="button flat image apply" data-command="apply-address" title="Apply" aria-label="Apply">${icon("i-adw-entry-apply")}</button></label>
    ${note ? `<p class="address-note${warn}" role="status">${esc(note)}</p>` : ""}`;
}

/* Apply checks the new address at once. It replaces the old one only when a
   feed answers; otherwise the text stays in the row, with the reason. */
function applyAddress() {
  const sid = state.manage.page;
  const edit = state.manage.edit;
  if (!edit || edit.status === "checking" || !SITES[sid]) return;
  const site = SITES[sid];
  const feed = feedsOf(sid).find((f) => f.id === edit.id);
  const text = edit.text.trim();
  if (!feed || !text || text === feedAddress(sid, feed)) return;
  const refocus = () => { const input = document.querySelector("[data-address]"); if (input) input.focus(); };
  state.manage.edit = { id: edit.id, text, status: "checking" };
  renderManage();
  refocus();
  window.setTimeout(() => {
    const current = state.manage.edit;
    const here = !!current && current.status === "checking" && current.id === edit.id;
    const reason = state.offline ? "You’re offline. Apply again when you reconnect."
      : /nofeed|missing|plain/.test(text) ? "There is no feed at this address. Check it on the site, then apply again." : "";
    if (reason) {
      if (!here) return;
      state.manage.edit = { id: edit.id, text, status: "failed", reason };
      renderManage();
      return refocus();
    }
    const target = site.feeds ? feed : site;
    const key = site.feeds ? "path" : "feed";
    const before = { address: target[key], error: target.error, checked: site.checked };
    target[key] = text;
    delete target.error;
    site.checked = "Just now";
    if (here) state.manage.edit = null;
    pushUndo(() => { target[key] = before.address; target.error = before.error; site.checked = before.checked; });
    render();
    toast(`${feed.name || site.name} has a new address`);
  }, 900);
}

/* A site's page opens with the failing feeds' addresses in sight. */
function showSite(page) {
  state.manage.page = page;
  state.manage.edit = null;
  state.manage.feeds = new Set(page === "root" ? [] : failures(page).map((f) => f.id));
  state.manage.reveal = page !== "root";
}

function manageSiteMarkup(sid) {
  const site = SITES[sid];
  const groupOptions = `<div class="row activatable combo-row" role="button" tabindex="0" data-choice="site-group" id="site-group-row"><div class="row-text"><span class="row-title">Group</span></div><span class="row-value">${esc(groupName(site.group))}</span>${icon("i-pan-down")}</div>`;
  const failing = failures(sid);
  let feeds;
  if (site.feeds) {
    const rows = site.feeds.map((f) => {
      const open = f.on && state.manage.feeds.has(f.id);
      const fails = failing.filter((x) => x.id === f.id);
      const subtitle = fails.length ? `<span class="row-subtitle warning">${esc(alertText(fails, false))}</span>`
        : `<span class="row-subtitle">${esc(feedAddress(sid, f).replace("https://", ""))}</span>`;
      // AdwExpanderRow: the whole row is the button, named after its title.
      return `<div class="row activatable expander-row${open ? " open" : ""}" role="button" tabindex="0" data-feed-expand="${f.id}" aria-label="${esc(f.name)}" aria-expanded="${open}"${f.on ? "" : ' aria-disabled="true"'}><div class="row-text"><span class="row-title">${esc(f.name)}</span>${subtitle}</div><button class="switch" role="switch" aria-checked="${f.on}" data-feed-switch="${f.id}" aria-label="Follow ${esc(f.name)}"></button>${icon("i-adw-expander-arrow", "icon expander-arrow")}</div>${open ? addressRow(sid, f) : ""}`;
    }).join("");
    feeds = `<section class="preferences-group">
      <div class="preferences-group-header"><div class="text"><h3 class="preferences-group-title">Feeds</h3><p class="preferences-group-description">${esc(site.name)} publishes ${site.feeds.length} feeds. Follow the ones you want.</p></div></div>
      <div class="boxed-list">${rows}</div>
    </section>`;
  } else {
    feeds = `<section class="preferences-group">
      <div class="preferences-group-header"><div class="text"><h3 class="preferences-group-title">Feed</h3></div></div>
      <div class="boxed-list">${addressRow(sid, { ...feedsOf(sid)[0], error: site.error })}</div>
    </section>`;
  }
  const last = failing.length ? `<span class="row-value warning-text">${esc(failing.length === 1 && !failing[0].name ? `Failing since ${failing[0].error.since}` : `${listJoin(failing.map((f) => f.name))} failing`)}</span>` : `<span class="row-value">${esc(site.checked || "Today, 10:20")}</span>`;
  return `<div class="toolbar-view" data-page="site">
    <header class="headerbar top-bar">
      <div class="start"><button class="button image" data-command="manage-back" title="Back (Alt+Left)" aria-label="Back">${icon("i-go-previous")}</button></div>
      <div class="title window-title"><span class="title" id="manage-title">${esc(site.name)}</span></div>
      <div class="end">${closeButton()}</div>
    </header>
    <div class="toolbar-content scroll"><div class="preferences-page">
      <section class="preferences-group">
        <div class="boxed-list">
          <label class="row entry-row" id="site-name-row"><div class="row-text"><input type="text" id="site-name" value="${esc(site.name)}" aria-label="Name"><span class="row-subtitle">Name</span></div>${icon("i-adw-entry-edit", "icon edit")}<button class="button flat image apply" data-command="rename-site" title="Apply" aria-label="Apply">${icon("i-adw-entry-apply")}</button></label>
          ${groupOptions}
          <div class="row"><div class="row-text"><span class="row-title">Site</span><span class="row-subtitle">${esc(site.host)}</span></div><button class="button flat image" data-command="open-site" title="Open Website" aria-label="Open Website">${icon("i-adw-external-link")}</button></div>
        </div>
      </section>
      <section class="preferences-group">
        <div class="preferences-group-header"><div class="text"><h3 class="preferences-group-title">Updates</h3></div></div>
        <div class="boxed-list">
          <div class="row activatable combo-row" role="button" tabindex="0" data-choice="site-frequency" id="site-frequency-row"><div class="row-text"><span class="row-title">Check for New Items</span></div><span class="row-value">${esc(frequencyLabel(site.every))}</span>${icon("i-pan-down")}</div>
          <div class="row"><div class="row-text"><span class="row-title">Mute Site</span><span class="row-subtitle">Keep its items out of All Items and ${esc(groupName(site.group))}. They stay in the site’s own list.</span></div><button class="switch" role="switch" aria-checked="${!!site.muted}" data-command="mute-switch" aria-label="Mute Site"></button></div>
          <div class="row"><div class="row-text"><span class="row-title">Last Update</span></div>${last}</div>
        </div>
      </section>
      ${feeds}
      <section class="preferences-group"><div class="boxed-list"><button class="button-row destructive" data-command="unsubscribe">Unsubscribe</button></div></section>
    </div></div>
  </div>`;
}

function renderManage() {
  const page = state.manage.page;
  const html = page === "root" || !SITES[page] ? manageRootMarkup() : manageSiteMarkup(page);
  const pages = $("manage-pages");
  const scroller = pages.querySelector(".toolbar-content");
  const before = pages.firstElementChild ? pages.firstElementChild.dataset.page : null;
  const now = page === "root" || !SITES[page] ? "root" : "site";
  if (before === "root" && scroller) state.manage.rootScroll = scroller.scrollTop;
  const top = before === now && scroller ? scroller.scrollTop : (now === "root" ? state.manage.rootScroll || 0 : 0);
  pages.innerHTML = html;
  const fresh = pages.querySelector(".toolbar-content");
  if (fresh) fresh.scrollTop = top;
  // Once, as the page opens: down to the address that needs a fix.
  const row = state.manage.reveal && pages.querySelector(".address-row.warning");
  if (fresh && row) {
    const note = (row.nextElementSibling || row).getBoundingClientRect();
    fresh.scrollTop += Math.max(0, note.bottom - fresh.getBoundingClientRect().bottom + 24);
  }
  state.manage.reveal = false;
}

function moveSite(sid, gid) {
  const site = SITES[sid];
  if (!site || site.group === gid) return;
  const before = site.group;
  site.group = gid;
  state.expanded.add(gid);
  pushUndo(() => { site.group = before; });
  render();
  toast(`${site.name} moved to ${groupName(gid)}`);
}

function unsubscribe(sid) {
  const site = SITES[sid];
  delete SITES[sid];
  const scope = state.scope;
  if (!scopeExists(scope)) state.scope = "all";
  state.manage.page = "root";
  pushUndo(() => { SITES[sid] = site; state.scope = scope; });
  render();
  toast(`Unsubscribed from ${site.name}`);
}

/* The choice popover: the menu of a GtkDropDown or an AdwComboRow. It opens
   without closing the popover it sits in. */
let choiceKind = null;

function openChoice(kind, anchor) {
  choiceKind = kind;
  let entries;
  if (kind === "add-group" || kind === "site-group") {
    const current = kind === "add-group" ? state.add.group : SITES[state.manage.page].group;
    entries = [...GROUPS, { id: "none", name: "Ungrouped" }].map((g) => ({ value: g.id, label: g.name, on: g.id === current }));
  } else {
    const current = SITES[state.manage.page].every;
    entries = FREQUENCIES.map((f) => ({ value: String(f.minutes), label: f.label + (f.minutes === DEFAULT_FREQUENCY ? " (Default)" : ""), on: f.minutes === current }));
  }
  $("choice-items").innerHTML = entries.map((e) => `<button class="menu-item" role="menuitemradio" data-keep-open data-choice-value="${e.value}" aria-checked="${e.on}"><span class="label">${esc(e.label)}</span></button>`).join("");
  const popover = $("choice-popover");
  popover.classList.add("open");
  Mockup.fitPopover(popover, anchor.querySelector(".row-value") || anchor);
}

function closeChoice() {
  $("choice-popover").classList.remove("open");
  choiceKind = null;
}

function choose(value) {
  const kind = choiceKind;
  closeChoice();
  if (kind === "add-group") {
    state.add.group = value;
    renderAdd();
  } else if (kind === "site-group") {
    moveSite(state.manage.page, value);
  } else if (kind === "site-frequency") {
    const site = SITES[state.manage.page];
    site.every = Number(value);
    renderManage();
    renderList();
  }
}

/* Groups: rename, create and delete. */
function openRename(mode, gid, anchor) {
  state.renameMode = mode;
  state.menuGroup = gid;
  openPopover("rename-popover", anchor);
  const heading = $("rename-popover").querySelector(".popover-heading");
  heading.textContent = mode === "new" ? "New Group" : "Rename Group";
  $("rename-confirm").textContent = mode === "new" ? "Create" : "Rename";
  $("rename-input").value = mode === "new" ? "" : groupName(gid);
  $("rename-input").placeholder = "Group name";
  $("rename-input").focus();
  $("rename-input").select();
}

function confirmRename() {
  const name = $("rename-input").value.trim();
  if (!name) return;
  Mockup.closePopovers();
  if (state.renameMode === "new") {
    const id = `group-${GROUPS.length + 1}`;
    GROUPS.push({ id, name });
    pushUndo(() => GROUPS.splice(GROUPS.findIndex((g) => g.id === id), 1));
    render();
    toast(`Group ${name} created`);
    return;
  }
  const group = GROUPS.find((g) => g.id === state.menuGroup);
  const before = group.name;
  group.name = name;
  pushUndo(() => { group.name = before; });
  render();
  toast(`Group renamed to ${name}`);
}

/* The order of the groups is the user's. The opposite entry of the same menu
   takes a move back, so it shows no toast. */
function moveGroup(gid, step) {
  const index = GROUPS.findIndex((g) => g.id === gid);
  const to = index + step;
  if (index < 0 || to < 0 || to >= GROUPS.length) return;
  GROUPS.splice(to, 0, ...GROUPS.splice(index, 1));
  render();
}

/* A deleted group's sites stay subscribed, under Ungrouped. */
function deleteGroup(gid) {
  const index = GROUPS.findIndex((g) => g.id === gid);
  if (index < 0) return;
  const [group] = GROUPS.splice(index, 1);
  const moved = sitesIn(gid);
  moved.forEach((sid) => { SITES[sid].group = "none"; });
  if (moved.length) state.expanded.add("none");
  const scope = state.scope;
  if (!scopeExists(scope)) state.scope = "all";
  pushUndo(() => {
    GROUPS.splice(index, 0, group);
    moved.forEach((sid) => { SITES[sid].group = gid; });
    state.scope = scope;
  });
  render();
  toast(`Group ${group.name} deleted`);
}

/* A static drag, for the screenshots: the row lifted over another group. */
function showDrag(sid, gid) {
  const row = document.querySelector(`[data-site-row="${sid}"]`);
  const target = document.querySelector(`[data-drop-group="${gid}"]`);
  if (!row || !target) return;
  row.classList.add("dragging");
  target.classList.add("drop-target");
  const dialog = $("manage-dialog");
  const box = dialog.getBoundingClientRect();
  const t = target.getBoundingClientRect();
  const r = row.getBoundingClientRect();
  const ghost = document.createElement("div");
  ghost.className = "drag-icon";
  ghost.innerHTML = row.innerHTML;
  ghost.querySelector(".icon.arrow").remove();
  ghost.style.width = `${Math.round(r.width - 24)}px`;
  ghost.style.left = `${Math.round(t.left - box.left + 36)}px`;
  ghost.style.top = `${Math.round(t.top - box.top + t.height - 30)}px`;
  dialog.append(ghost);
}

/* ===========================================================================
 * Events.
 * ======================================================================== */

document.addEventListener("click", (event) => {
  const t = event.target;

  if (!t.closest("#choice-popover") && !t.closest("[data-choice]")) closeChoice();

  const area = t.closest("[data-area]");
  if (area) return openArea(area.dataset.area);

  const expand = t.closest("[data-expand]");
  if (expand) return toggleExpanded(expand.dataset.expand);

  const scopeRow = t.closest("[data-scope]");
  if (scopeRow) return selectScope(scopeRow.dataset.scope);

  const version = t.closest("[data-version]");
  if (version) {
    state.version = Number(version.dataset.version);
    return renderPreview();
  }

  const row = t.closest("[data-item]");
  if (row) return setCursor(row.dataset.item, { byUser: true, open: true });

  if (t.closest("#back-button, #list-back-button")) return Mockup.shell.back();
  if (t.closest("#search-button")) return toggleSearch();
  if (t.closest("#open-button")) return toast("Opened in the web browser", { undoable: false });

  const action = t.closest("[data-action]");
  if (action) {
    if (action.dataset.action === "save") triage("saved");
    if (action.dataset.action === "dismiss") triage("dismissed");
    if (action.dataset.action === "open") toast("Opened in the web browser", { undoable: false });
    return;
  }

  const suggestion = t.closest("[data-suggestion]");
  if (suggestion) {
    const s = SUGGESTIONS[Number(suggestion.dataset.suggestion)];
    $("topic-name").value = s.name;
    $("topic-words").value = s.words.join(", ");
    return;
  }

  const groupMenu = t.closest("[data-group-menu]");
  if (groupMenu) {
    state.menuGroup = groupMenu.dataset.groupMenu;
    const index = GROUPS.findIndex((g) => g.id === state.menuGroup);
    $("group-up").disabled = index === 0;
    $("group-down").disabled = index === GROUPS.length - 1;
    return;
  }

  const manage = t.closest("[data-manage]");
  if (manage && manage.dataset.manage) return openManage(manage.dataset.manage);

  const choice = t.closest("[data-choice]");
  if (choice) {
    if (choiceKind === choice.dataset.choice && $("choice-popover").classList.contains("open")) return closeChoice();
    return openChoice(choice.dataset.choice, choice);
  }
  const choiceValue = t.closest("[data-choice-value]");
  if (choiceValue) return choose(choiceValue.dataset.choiceValue);

  const addFeed = t.closest("[data-add-feed]");
  if (addFeed) {
    state.add.feeds[addFeed.dataset.addFeed] = addFeed.getAttribute("aria-checked") !== "true";
    return renderAdd();
  }
  if (t.closest("#add-confirm")) return subscribe();
  if (t.closest("#topic-confirm")) return saveTopic();
  if (t.closest("#rename-confirm")) return confirmRename();

  const feedSwitch = t.closest("[data-feed-switch]");
  if (feedSwitch) {
    const site = SITES[state.manage.page];
    const feed = site.feeds.find((f) => f.id === feedSwitch.dataset.feedSwitch);
    feed.on = !feed.on;
    if (!scopeExists(state.scope)) state.scope = `s:${state.manage.page}`;
    return render();
  }

  const feedExpand = t.closest("[data-feed-expand]:not([aria-disabled])");
  if (feedExpand) {
    const id = feedExpand.dataset.feedExpand;
    if (!state.manage.feeds.delete(id)) state.manage.feeds.add(id);
    renderManage();
    return document.querySelector(`[data-feed-expand="${id}"]`).focus();
  }

  const siteRow = t.closest("[data-site-row]");
  if (siteRow && !t.closest(".drag-handle")) {
    showSite(siteRow.dataset.siteRow);
    return renderManage();
  }

  const mock = t.closest("[data-mock]");
  if (mock) {
    if (mock.dataset.mock === "offline") state.offline = !state.offline;
    if (mock.dataset.mock === "fail") {
      const feed = feedById("wire-opinion");
      if (feed.error) delete feed.error; else feed.error = { ...FEED_ERROR };
    }
    if (mock.dataset.mock === "empty") {
      state.empty = !state.empty;
      state.scope = "all";
      placeCursor();
    }
    return render();
  }

  const command = t.closest("[data-command]");
  if (!command) return;
  const c = command.dataset.command;
  const contextScope = t.closest("#context-menu") ? state.context : null;
  const { kind: ckind, id: cid } = parseScope(contextScope || state.scope);
  const item = cursorItem();
  switch (c) {
    case "group-by-site":
      if (!canGroupBySite()) return;
      if (state.groupBy.has(state.scope)) state.groupBy.delete(state.scope); else state.groupBy.add(state.scope);
      renderList();
      return scrollCursorIntoView();
    case "dismiss-seen": return dismissSeen();
    case "sync": return syncNow();
    case "manage": return openManage("root");
    case "import":
      pushUndo(() => {});   // the mockup imports nothing
      return toast("Imported 23 subscriptions in 4 groups");
    case "export": return toast("Exported 14 subscriptions", { undoable: false });
    case "add": return openPopover("add-popover", $("add-button"));
    case "open-site": event.preventDefault(); return toast("Opened in the web browser", { undoable: false });
    case "copy": return toast("Link copied", { undoable: false });
    case "mark-seen": return markAllSeen(contextScope || state.scope);
    case "mute-site": if (item) toggleMuteSite(shownVersion(item).site); return;
    case "edit-subscription": if (item) openManage(shownVersion(item).site); return;
    case "mute-context": return toggleMuteSite(cid);
    case "edit-context": return openManage(ckind === "f" ? feedOwner(cid) : cid);
    case "rename-group-context":
      openManage("root");
      return window.setTimeout(() => openRename("rename", cid, $(`group-menu-${cid}`)), 0);
    case "edit-topic": {
      if (contextScope && contextScope !== state.scope) selectScope(contextScope);
      const topic = topicById(parseScope(state.scope).id);
      prepareTopicPopover(topic);
      return window.setTimeout(() => openPopover("topic-popover", $("scope-action")), 0);
    }
    case "mute-topic": {
      const topic = topicById(cid);
      topic.muted = !topic.muted;
      pushUndo(() => { topic.muted = !topic.muted; });
      render();
      return toast(topic.muted ? `Topic ${topic.name} muted` : `Topic ${topic.name} unmuted`);
    }
    case "delete-topic": {
      const index = TOPICS.findIndex((x) => x.id === cid);
      const [topic] = TOPICS.splice(index, 1);
      const scope = state.scope;
      if (!scopeExists(scope)) state.scope = "all";
      pushUndo(() => { TOPICS.splice(index, 0, topic); state.scope = scope; });
      render();
      return toast(`Topic ${topic.name} deleted`);
    }
    case "close-manage": return closeManage();
    case "manage-back": state.manage.page = "root"; return renderManage();
    case "manage-search":
      state.manage.search = !state.manage.search;
      if (!state.manage.search) state.manage.query = "";
      renderManage();
      if (state.manage.search) $("manage-search").focus();
      return;
    case "rename-group": return openRename("rename", state.menuGroup, $(`group-menu-${state.menuGroup}`));
    case "group-up": return moveGroup(state.menuGroup, -1);
    case "group-down": return moveGroup(state.menuGroup, 1);
    case "delete-group": return deleteGroup(state.menuGroup);
    case "new-group": return openRename("new", null, $("new-group-button"));
    case "rename-site": {
      const site = SITES[state.manage.page];
      const name = $("site-name").value.trim();
      if (!name || name === site.name) return;
      const before = site.name;
      site.name = name;
      pushUndo(() => { site.name = before; });
      render();
      return toast(`Renamed to ${name}`);
    }
    case "mute-switch": {
      return toggleMuteSite(state.manage.page);
    }
    case "apply-address": return applyAddress();
    case "unsubscribe": return unsubscribe(state.manage.page);
    default:
  }
});

/* Opens a popover from code. */
function openPopover(id, anchor) {
  if (id === "add-popover") prepareAdd();
  Mockup.openPopover(id, anchor);
}

/* The popovers opened by their buttons get their content first. */
document.addEventListener("click", (event) => {
  const trigger = event.target.closest("[data-popover]");
  if (!trigger) return;
  if (trigger.dataset.popover === "topic-popover" && trigger.id === "new-topic-button") prepareTopicPopover(null);
  if (trigger.dataset.popover === "add-popover") prepareAdd();
}, true);

document.addEventListener("contextmenu", (event) => {
  const row = event.target.closest("[data-scope]");
  if (!row) return;
  event.preventDefault();
  openContextMenu(row.dataset.scope, event.clientX, event.clientY);
});

document.addEventListener("input", (event) => {
  if (event.target.id === "search-input") {
    search(event.target.value);
  } else if (event.target.id === "add-url") {
    lookUp(event.target.value);
  } else if (event.target.id === "manage-search") {
    state.manage.query = event.target.value;
    const position = event.target.selectionStart;
    renderManage();
    const input = $("manage-search");
    input.focus();
    input.setSelectionRange(position, position);
  } else if (event.target.dataset.address) {
    const id = event.target.dataset.address;
    const feed = feedsOf(state.manage.page).find((f) => f.id === id);
    state.manage.edit = { id, text: event.target.value, status: "typing" };
    event.target.closest(".entry-row").classList.toggle("changed", event.target.value.trim() !== feedAddress(state.manage.page, feed));
  } else if (event.target.id === "site-name") {
    $("site-name-row").classList.toggle("changed", event.target.value.trim() !== SITES[state.manage.page].name);
  }
});

/* Drag a site between groups. */
let dragged = null;
document.addEventListener("dragstart", (event) => {
  const row = event.target.closest && event.target.closest("[data-site-row]");
  if (!row) return;
  dragged = row.dataset.siteRow;
  row.classList.add("dragging");
  event.dataTransfer.effectAllowed = "move";
  event.dataTransfer.setData("text/plain", dragged);
});
document.addEventListener("dragover", (event) => {
  const list = event.target.closest && event.target.closest("[data-drop-group]");
  if (!dragged) return;
  document.querySelectorAll(".drop-target").forEach((el) => { if (el !== list) el.classList.remove("drop-target"); });
  if (!list) return;
  event.preventDefault();
  list.classList.add("drop-target");
});
document.addEventListener("drop", (event) => {
  const list = event.target.closest && event.target.closest("[data-drop-group]");
  if (!list || !dragged) return;
  event.preventDefault();
  const sid = dragged;
  dragged = null;
  moveSite(sid, list.dataset.dropGroup);
});
document.addEventListener("dragend", () => {
  dragged = null;
  document.querySelectorAll(".dragging, .drop-target").forEach((el) => el.classList.remove("dragging", "drop-target"));
});

let popoverWasOpen = false;
document.addEventListener("keydown", () => { popoverWasOpen = !!document.querySelector(".popover.open"); }, true);

document.addEventListener("keydown", (event) => {
  const key = event.key;
  const typing = event.target.matches("input, textarea");
  const popoverOpen = popoverWasOpen;

  if (key === "Enter" && typing) {
    if (event.target.id === "topic-name" || event.target.id === "topic-words") return saveTopic();
    if (event.target.id === "rename-input") return confirmRename();
    if (event.target.id === "site-name") return command("rename-site");
    if (event.target.id === "add-url") return lookUp(event.target.value);
    if (event.target.dataset.address) return applyAddress();
  }

  if (state.manage.open) {
    if (key === "Escape" && !popoverOpen) {
      if (state.manage.search) { state.manage.search = false; state.manage.query = ""; return renderManage(); }
      if (state.manage.page !== "root") { state.manage.page = "root"; return renderManage(); }
      return closeManage();
    }
    if (event.altKey && key === "ArrowLeft") { state.manage.page = "root"; return renderManage(); }
    if (event.ctrlKey && !event.shiftKey && key.toLowerCase() === "z" && !typing) { event.preventDefault(); return undo(); }
    if (event.ctrlKey && key.toLowerCase() === "f" && state.manage.page === "root") {
      event.preventDefault();
      state.manage.search = true;
      renderManage();
      return $("manage-search").focus();
    }
    if ((key === "Enter" || key === " ") && event.target.matches("[data-site-row], [data-feed-expand], .combo-row")) {
      event.preventDefault();
      return event.target.click();
    }
    return;
  }

  if (event.ctrlKey && ["1", "2", "3", "4"].includes(key)) {
    event.preventDefault();
    return openArea(AREAS[Number(key) - 1].key);
  }
  if (event.ctrlKey && !event.shiftKey) {
    const k = key.toLowerCase();
    if (k === "f") { event.preventDefault(); return toggleSearch(true); }
    if (k === "n") { event.preventDefault(); return openPopover("add-popover", $("add-button")); }
    if (k === "r") { event.preventDefault(); return syncNow(); }
    if (k === "o") { event.preventDefault(); return toast("Opened in the web browser", { undoable: false }); }
    if (k === "l" && !typing) { event.preventDefault(); return toast("Link copied", { undoable: false }); }
    if (k === "z" && !typing) { event.preventDefault(); return undo(); }
  }
  if (key === "F10" && event.shiftKey) {
    const row = event.target.closest("[data-scope]");
    if (row) { event.preventDefault(); const r = row.getBoundingClientRect(); openContextMenu(row.dataset.scope, r.left + 40, r.bottom); }
    return;
  }
  if (key === "F10") { event.preventDefault(); return openPopover("main-menu", $("main-menu-button")); }
  if (key === "Escape" && $("search-bar").classList.contains("open") && !popoverOpen) return toggleSearch(false);
  if (event.altKey && key === "ArrowLeft") return Mockup.shell.back();
  if (event.target.id === "search-input" && (key === "Enter" || key === "ArrowDown")) {
    event.preventDefault();
    const row = scrollCursorIntoView();
    if (row) row.focus({ preventScroll: true });
    return;
  }
  if (typing || event.ctrlKey || event.metaKey || event.altKey || popoverOpen) return;
  if (treeKey(event)) return event.preventDefault();

  // A focused button or link keeps its own Enter and Space.
  const control = event.target.closest && event.target.closest("button, a, [role='button']");
  if (control && (key === "Enter" || (key === " " && !control.closest("[data-scope]")))) return;
  const inPreview = event.target.closest && event.target.closest("#reader-pane");
  if (inPreview && ["ArrowDown", "ArrowUp", "Home", "End"].includes(key)) return;

  const handled = {
    ArrowDown: () => moveCursor(1),
    ArrowUp: () => moveCursor(-1),
    Home: () => moveCursorTo(0),
    End: () => moveCursorTo(-1),
    j: () => moveCursor(1),
    k: () => moveCursor(-1),
    J: () => moveScope(1),
    K: () => moveScope(-1),
    s: () => triage("saved"),
    x: () => triage("dismissed"),
    X: () => dismissSeen(),
    " ": () => space(event.shiftKey),
    Enter: () => {
      if (!cursorItem()) return;
      setCursor(state.cursor, { byUser: true, open: true });
      $("preview-scroll").focus({ preventScroll: true });
    },
    ContextMenu: () => {
      const row = event.target.closest("[data-scope]");
      if (row) { const r = row.getBoundingClientRect(); openContextMenu(row.dataset.scope, r.left + 40, r.bottom); }
    },
  }[key];
  if (handled) {
    event.preventDefault();
    $("shell").classList.add("keyboard");
    handled();
  }
});

document.addEventListener("pointerdown", () => $("shell").classList.remove("keyboard"));

function command(name) {
  const button = document.createElement("button");
  button.dataset.command = name;
  button.hidden = true;
  $("shell").append(button);
  button.click();
  button.remove();
}

/* ===========================================================================
 * Start, from the URL (see the comment at the top of this file).
 * ======================================================================== */

(function start() {
  const p = Mockup.params;
  renderAreaSwitcher();
  if (p.get("state") === "empty") state.empty = true;
  if (p.get("banner") === "offline") state.offline = true;
  if (p.get("fail") && feedById(p.get("fail"))) feedById(p.get("fail")).error = { ...FEED_ERROR };
  (p.get("expand") || "").split(",").filter(Boolean).forEach((id) => state.expanded.add(id));
  (p.get("collapse") || "").split(",").filter(Boolean).forEach((id) => state.expanded.delete(id));
  const scope = p.get("scope");
  if (scope && scopeExists(scope)) {
    state.scope = scope;
    const { kind, id } = parseScope(scope);
    if (kind === "s") state.expanded.add(SITES[id].group);
    if (kind === "f") { state.expanded.add(SITES[feedOwner(id)].group); state.expanded.add(feedOwner(id)); }
  }
  if (p.get("groupby") === "site") state.groupBy.add(state.scope);

  const items = visibleItems();
  const wanted = p.get("item");
  if (wanted && items.some((i) => i.id === wanted)) { state.cursor = wanted; if (!narrow()) see(wanted); }
  else if (wanted !== "none") placeCursor();

  const triageDemo = p.get("triage");
  if (p.get("updating")) state.updating = true;
  if (p.get("version")) state.version = Number(p.get("version"));

  // Add a Subscription, already at a state.
  const add = p.get("add");
  if (add) {
    state.add.host = add === "missing" ? "plainsite.example" : "tidewater.example";
    state.add.state = add;
    $("add-url").value = `https://${state.add.host}`;
  }
  render();
  if (p.get("version")) { state.version = Number(p.get("version")); renderPreview(); }
  prepareAdd();
  if (p.get("popover") === "topic-popover") prepareTopicPopover(null);

  if (p.get("search") !== null) {
    $("search-bar").classList.add("open");
    $("search-button").setAttribute("aria-pressed", "true");
    $("search-input").value = p.get("search");
    search(p.get("search"));
  }
  if (p.get("page") === "sections") Mockup.shell.showItems(false);
  if (p.get("page") === "preview") Mockup.shell.showContent(true);
  if (p.get("sidebar") === "open") Mockup.shell.setSidebar(true);
  if (p.get("sidebar") === "hidden") Mockup.shell.setSidebar(false);

  // The triage states are made by triage: J, S, X, J, then J and Shift+X.
  if (triageDemo) {
    const row = document.querySelector(`.item-row[data-item="${state.cursor}"]`);
    if (narrow()) { see(state.cursor); row.focus({ preventScroll: true }); }
    moveCursor(1);
    triage("saved");
    triage("dismissed");
    moveCursor(1);
    if (triageDemo === "seen") { moveCursor(1); dismissSeen(); }
    const last = document.querySelector(".toast-title").textContent;
    toast(last === "Item dismissed" || triageDemo === "seen" ? last : "Item dismissed", { sticky: true });
  }

  const manage = p.get("manage");
  if (manage) {
    if (p.get("msearch")) { state.manage.search = true; state.manage.query = p.get("msearch"); }
    openManage(manage === "root" ? "root" : manage);
  }

  window.addEventListener("load", () => {
    scrollCursorIntoView();
    if (p.get("drag")) {
      const [sid, gid] = p.get("drag").split(":");
      showDrag(sid, gid);
    }
    if (p.get("context")) {
      const row = document.querySelector(`[data-scope="${p.get("context")}"]`);
      if (row) {
        const r = row.getBoundingClientRect();
        openContextMenu(row.dataset.scope, r.left + r.width * 0.55, r.top + r.height * 0.7);
      }
    }
    if (triageDemo && narrow()) $("shell").classList.add("keyboard");
    if (p.get("scroll")) {
      const el = $("preview-scroll");
      el.scrollTop = Number(p.get("scroll")) * (el.scrollHeight - el.clientHeight);
      el.dispatchEvent(new Event("scroll"));
    }
  });
})();
