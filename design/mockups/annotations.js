/*
 * SPDX-FileCopyrightText: 2026 Ricardo Paiva
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

// Lectern design mockups: annotations (TAR-025).
//
// Load it after mockup.js. Part 1 holds pieces the reader mockups can reuse
// as they are (window.Annotations): anchoring a quote in the text, the
// Markdown subset, sketch and mind map rendering, note previews and the
// contrast formula. Part 2 is the made-up content. Part 3 is this page.
//
// URL parameters (besides mockup.js's theme, accent, popover, tooltip and
// controls):
//
//   sidebar=hidden|open        the shell's sections pane (F9)
//   page=list|sections         narrow: another page than the reader
//   background=light|sepia|dark|black   the reading background
//   panel=open                 the annotations panel
//   scroll=<id>                scroll the reader to an annotation
//   active=<id>                show a highlight as hovered
//   note=<id>                  open a highlight's popover
//   select=1                   a selection with the annotation bar
//   lookup=1                   the dictionary popover on "marginalia"
//   editor=<id>                open the note editor on an annotation
//   edit=<n>                   in the editor: text block n in its source
//   editor-scroll=<px>         in the editor: scroll down
//   filter=<color>[,<color>]   panel: color filters
//   type=<type>                panel: highlights, notes, text, image,
//                              sketch or mindmap
//   row-menu=<id>              panel: a row's menu
//   panel-scroll=end           panel: scroll to the end
//   margins=<px>               the reader's margins, 12 to 72 (24)
//   reattach=<id>              the reattach banner for a "not found" one
//   specimen=1                 the color specimen (mockup only)
//   state=empty                no annotations

(function () {
  "use strict";

  /* =========================================================================
   * Part 1: reusable pieces
   * ====================================================================== */

  const COLORS = [
    { id: "yellow", name: "Yellow" },
    { id: "green", name: "Green" },
    { id: "blue", name: "Blue" },
    { id: "pink", name: "Pink" },
    { id: "purple", name: "Purple" },
  ];

  const KINDS = {
    text: { name: "Text", icon: "i-insert-text", filter: "Text" },
    image: { name: "Image", icon: "i-insert-image", filter: "Images" },
    sketch: { name: "Sketch", icon: "i-brush", filter: "Sketches" },
    mindmap: { name: "Mind Map", icon: "i-mind-map", filter: "Mind Maps" },
  };

  const esc = (text) => String(text).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const icon = (name, cls = "icon") => `<svg class="${cls}" aria-hidden="true"><use href="#${name}"/></svg>`;

  // --- Anchoring ------------------------------------------------------------
  //
  // The core stores a W3C text quote selector (the quote, with its prefix
  // and suffix) and a text position selector. Here the quote is searched in
  // the text and the position breaks ties; a quote that is not in the text
  // any more is "not found".

  function textIndex(root) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const nodes = [];
    let text = "";
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      nodes.push({ node, start: text.length });
      text += node.data;
    }
    return { text, nodes };
  }

  function findQuote(index, quote, hint) {
    let best = -1;
    let from = 0;
    let pos;
    while ((pos = index.text.indexOf(quote, from)) !== -1) {
      if (best === -1 || (hint !== undefined && Math.abs(pos - hint) < Math.abs(best - hint))) best = pos;
      from = pos + 1;
    }
    return best === -1 ? null : { start: best, end: best + quote.length };
  }

  // Wrap the text from start to end in elements made by make(), one per
  // text run, as foliate-js draws one rectangle per line box.
  function wrapRange(index, start, end, make) {
    const marks = [];
    index.nodes.forEach(({ node, start: nodeStart }) => {
      const nodeEnd = nodeStart + node.data.length;
      if (nodeEnd <= start || nodeStart >= end) return;
      const a = Math.max(start, nodeStart) - nodeStart;
      const b = Math.min(end, nodeEnd) - nodeStart;
      if (!node.data.slice(a, b).trim()) return;
      let target = node;
      if (a > 0) target = target.splitText(a);
      if (b - a < target.data.length) target.splitText(b - a);
      const mark = make();
      target.parentNode.insertBefore(mark, target);
      mark.appendChild(target);
      marks.push(mark);
    });
    return marks;
  }

  // A DOM range as offsets in root's text, trimmed of outer spaces.
  function rangeOffsets(range, root) {
    const before = document.createRange();
    before.selectNodeContents(root);
    before.setEnd(range.startContainer, range.startOffset);
    let start = before.toString().length;
    const text = range.toString();
    let end = start + text.length;
    start += text.length - text.trimStart().length;
    end -= text.length - text.trimEnd().length;
    return end > start ? { start, end } : null;
  }

  // --- Markdown (the subset notes need) -------------------------------------

  function inline(text) {
    return esc(text)
      .replace(/`([^`]+)`/g, "<code>$1</code>")
      .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
      .replace(/(^|[^*])\*([^*\s][^*]*)\*/g, "$1<em>$2</em>")
      .replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, '<a href="$2">$1</a>');
  }

  function markdown(source) {
    let html = "";
    let para = [];
    let list = null;
    const endPara = () => {
      if (para.length) html += `<p>${inline(para.join(" "))}</p>`;
      para = [];
    };
    const endList = () => {
      if (list) html += `</${list}>`;
      list = null;
    };
    for (const raw of source.split("\n")) {
      const line = raw.trim();
      let m;
      if (!line) { endPara(); endList(); continue; }
      if ((m = line.match(/^#{1,6}\s+(.*)$/))) { endPara(); endList(); html += `<h3>${inline(m[1])}</h3>`; continue; }
      if ((m = line.match(/^>\s?(.*)$/))) { endPara(); endList(); html += `<blockquote>${inline(m[1])}</blockquote>`; continue; }
      if ((m = line.match(/^([-*]|\d+\.)\s+(.*)$/))) {
        endPara();
        const kind = /\d/.test(m[1]) ? "ol" : "ul";
        if (list !== kind) { endList(); html += `<${kind}>`; list = kind; }
        html += `<li>${inline(m[2])}</li>`;
        continue;
      }
      endList();
      para.push(line);
    }
    endPara();
    endList();
    return html;
  }

  // The source as the GtkTextView shows it: the text face, marks dimmed.
  function inlineSource(text) {
    const re = /(\*\*[^*]+\*\*|\*[^*\s][^*]*\*|`[^`]+`|\[[^\]]+\]\([^)\s]+\))/g;
    let out = "";
    let last = 0;
    let m;
    while ((m = re.exec(text))) {
      out += esc(text.slice(last, m.index));
      const t = m[0];
      if (t.startsWith("**")) {
        out += `<span class="syn-strong"><span class="syn-mark">**</span>${esc(t.slice(2, -2))}<span class="syn-mark">**</span></span>`;
      } else if (t.startsWith("`")) {
        out += `<span class="syn-code">${esc(t)}</span>`;
      } else if (t.startsWith("[")) {
        const link = t.match(/^\[([^\]]+)\]\(([^)]+)\)$/);
        out += `<span class="syn-mark">[</span><span class="syn-link">${esc(link[1])}</span><span class="syn-mark">](${esc(link[2])})</span>`;
      } else {
        out += `<span class="syn-em"><span class="syn-mark">*</span>${esc(t.slice(1, -1))}<span class="syn-mark">*</span></span>`;
      }
      last = m.index + t.length;
    }
    return out + esc(text.slice(last));
  }

  function markdownSource(source) {
    return source.split("\n").map((line) => {
      let m;
      if ((m = line.match(/^(#{1,6}\s+)(.*)$/))) return `<span class="syn-heading"><span class="syn-mark">${esc(m[1])}</span>${inlineSource(m[2])}</span>`;
      if ((m = line.match(/^(\s*)([-*]|\d+\.)(\s+)(.*)$/))) return `${m[1]}<span class="syn-list">${esc(m[2])}</span>${m[3]}${inlineSource(m[4])}`;
      if ((m = line.match(/^(>\s?)(.*)$/))) return `<span class="syn-mark">${esc(m[1])}</span><span class="syn-em">${inlineSource(m[2])}</span>`;
      return inlineSource(line);
    }).join("\n");
  }

  // One line of plain-ish text for a list row.
  function markdownLine(source) {
    return inline(source.replace(/^#{1,6}\s+/gm, "").replace(/^\s*([-*]|\d+\.)\s+/gm, "").replace(/\s*\n+\s*/g, " "));
  }

  // --- Sketches -------------------------------------------------------------
  //
  // A sketch is a list of strokes in a 400 x 300 space: { ink, width,
  // points: [[x, y, pressure], ...] }. Ink is a name (ink, blue, red,
  // green), so the color follows the style. A stroke is drawn as a filled
  // outline whose half-width follows the pressure, with round ends.

  const SKETCH_W = 400;
  const SKETCH_H = 300;

  function strokePath(stroke) {
    const pts = stroke.points;
    const radius = (p) => Math.max(0.4, (stroke.width * (0.3 + 0.7 * p)) / 2);
    const f = (n) => n.toFixed(1);
    if (pts.length === 1) {
      const [x, y, p] = pts[0];
      const r = radius(p);
      return `M${f(x - r)} ${f(y)}a${f(r)} ${f(r)} 0 1 0 ${f(2 * r)} 0a${f(r)} ${f(r)} 0 1 0 ${f(-2 * r)} 0z`;
    }
    const left = [];
    const right = [];
    pts.forEach(([x, y, p], i) => {
      const [px, py] = pts[Math.max(0, i - 1)];
      const [nx, ny] = pts[Math.min(pts.length - 1, i + 1)];
      let dx = nx - px;
      let dy = ny - py;
      const len = Math.hypot(dx, dy) || 1;
      dx /= len;
      dy /= len;
      const r = radius(p);
      left.push([x - dy * r, y + dx * r]);
      right.push([x + dy * r, y - dx * r]);
    });
    const rEnd = radius(pts[pts.length - 1][2]);
    const rStart = radius(pts[0][2]);
    let d = `M${f(left[0][0])} ${f(left[0][1])}`;
    for (let i = 1; i < left.length; i++) d += `L${f(left[i][0])} ${f(left[i][1])}`;
    const lastRight = right[right.length - 1];
    d += `A${f(rEnd)} ${f(rEnd)} 0 0 0 ${f(lastRight[0])} ${f(lastRight[1])}`;
    for (let i = right.length - 2; i >= 0; i--) d += `L${f(right[i][0])} ${f(right[i][1])}`;
    d += `A${f(rStart)} ${f(rStart)} 0 0 0 ${f(left[0][0])} ${f(left[0][1])}Z`;
    return d;
  }

  function strokesMarkup(strokes) {
    return strokes.map((s) => `<path class="stroke" data-ink="${s.ink}" d="${strokePath(s)}"/>`).join("");
  }

  function sketchSvg(strokes, label = "Sketch") {
    return `<svg viewBox="0 0 ${SKETCH_W} ${SKETCH_H}" role="img" aria-label="${esc(label)}"><g class="strokes">${strokesMarkup(strokes)}</g></svg>`;
  }

  // --- Mind maps --------------------------------------------------------------
  //
  // A tree of { id, text, children } that grows to the right: each depth is
  // a column as wide as its widest node; a parent is centered on its
  // children.

  function layoutTree(root, measure, gaps = { x: 36, y: 10 }) {
    const widths = [];
    (function walk(node, depth) {
      const size = measure(node);
      node._w = size.w;
      node._h = size.h;
      widths[depth] = Math.max(widths[depth] || 0, size.w);
      (node.children || []).forEach((child) => walk(child, depth + 1));
    })(root, 0);
    const xs = [0];
    for (let d = 1; d < widths.length; d++) xs[d] = xs[d - 1] + widths[d - 1] + gaps.x;
    let y = 0;
    (function place(node, depth) {
      node._x = xs[depth];
      const kids = node.children || [];
      if (!kids.length) {
        node._y = y;
        y += node._h + gaps.y;
        return;
      }
      kids.forEach((child) => place(child, depth + 1));
      const first = kids[0];
      const last = kids[kids.length - 1];
      node._y = (first._y + first._h / 2 + last._y + last._h / 2) / 2 - node._h / 2;
    })(root, 0);
    return { width: xs[xs.length - 1] + widths[widths.length - 1], height: Math.max(y - gaps.y, root._h) };
  }

  function eachNode(root, fn, parent = null) {
    fn(root, parent);
    (root.children || []).forEach((child) => eachNode(child, fn, root));
  }

  function linkPath(parent, child, pad = 0) {
    const x1 = parent._x + parent._w + pad;
    const y1 = parent._y + parent._h / 2 + pad;
    const x2 = child._x + pad;
    const y2 = child._y + child._h / 2 + pad;
    const mid = (x1 + x2) / 2;
    return `M${x1.toFixed(1)} ${y1.toFixed(1)}C${mid.toFixed(1)} ${y1.toFixed(1)} ${mid.toFixed(1)} ${y2.toFixed(1)} ${x2.toFixed(1)} ${y2.toFixed(1)}`;
  }

  // A thumbnail: estimated widths, 11 px text.
  function mindmapSvg(root) {
    const pad = 10;
    const size = layoutTree(root, (n) => ({ w: Math.min(150, n.text.length * 5.9 + 16), h: 20 }), { x: 22, y: 7 });
    let links = "";
    let nodes = "";
    eachNode(root, (node, parent) => {
      if (parent) links += `<path class="mm-thumb-link" d="${linkPath(parent, node, pad)}"/>`;
      const max = Math.floor((node._w - 14) / 5.9);
      const label = node.text.length > max ? `${node.text.slice(0, max - 1)}…` : node.text;
      nodes += `<rect class="${node === root ? "mm-thumb-root" : "mm-thumb-node"}" x="${(node._x + pad).toFixed(1)}" y="${(node._y + pad).toFixed(1)}" width="${node._w.toFixed(1)}" height="20" rx="6"/>`;
      nodes += `<text class="mm-thumb-text" x="${(node._x + pad + 8).toFixed(1)}" y="${(node._y + pad + 14).toFixed(1)}"${node === root ? ' font-weight="700"' : ""}>${esc(label)}</text>`;
    });
    const w = size.width + pad * 2;
    const h = Math.max(size.height + pad * 2, w * 0.5);
    const shift = (h - size.height - pad * 2) / 2;
    return `<svg viewBox="0 ${(-shift).toFixed(1)} ${w.toFixed(1)} ${h.toFixed(1)}" role="img" aria-label="Mind map: ${esc(root.text)}">${links}${nodes}</svg>`;
  }

  // --- Note previews ----------------------------------------------------------

  function previewHtml(annotation, art) {
    return `<div class="note-preview">${annotation.blocks.map((b) => {
      if (b.kind === "text") return b.md.trim() ? `<div class="md">${markdown(b.md)}</div>` : "";
      if (b.kind === "image") {
        return b.art ? `<div class="block-thumb kind-image">${art(b.art)}</div>${b.caption ? `<div class="block-caption">${esc(b.caption)}</div>` : ""}` : "";
      }
      if (b.kind === "sketch") return b.strokes.length ? `<div class="block-thumb kind-sketch">${sketchSvg(b.strokes)}</div>` : "";
      if (b.kind === "mindmap") return `<div class="block-thumb kind-mindmap">${mindmapSvg(b.root)}</div>`;
      return "";
    }).join("")}</div>`;
  }

  // --- Contrast (WCAG 2) --------------------------------------------------------

  function parseColor(value) {
    const nums = value.match(/[\d.]+%?/g).map((v) => (v.endsWith("%") ? parseFloat(v) / 100 : parseFloat(v)));
    if (value.startsWith("color(")) return { r: nums[0] * 255, g: nums[1] * 255, b: nums[2] * 255, a: nums[3] ?? 1 };
    return { r: nums[0], g: nums[1], b: nums[2], a: nums[3] ?? 1 };
  }

  function over(top, bottom) {
    const a = top.a;
    return { r: top.r * a + bottom.r * (1 - a), g: top.g * a + bottom.g * (1 - a), b: top.b * a + bottom.b * (1 - a), a: 1 };
  }

  function luminance({ r, g, b }) {
    const lin = (c) => {
      const v = c / 255;
      return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
    };
    return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
  }

  function contrast(x, y) {
    const [hi, lo] = [luminance(x), luminance(y)].sort((p, q) => q - p);
    return (hi + 0.05) / (lo + 0.05);
  }

  window.Annotations = {
    COLORS, KINDS, textIndex, findQuote, wrapRange, rangeOffsets, markdown, markdownSource,
    markdownLine, strokePath, sketchSvg, layoutTree, mindmapSvg, previewHtml, parseColor, over, contrast,
  };

  /* =========================================================================
   * Part 2: made-up content
   * ====================================================================== */

  // A small seeded random source, so the hand-drawn sketch is the same on
  // every load.
  function seeded(seed) {
    return () => {
      seed = (seed + 0x6d2b79f5) | 0;
      let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  // A stroke along a polyline, as a hand would draw it: a little wobble and
  // a pressure that rises and falls.
  function handStroke(path, ink, width, rand) {
    const pts = [];
    for (let i = 0; i < path.length - 1; i++) {
      const [x1, y1] = path[i];
      const [x2, y2] = path[i + 1];
      const n = Math.max(1, Math.round(Math.hypot(x2 - x1, y2 - y1) / 5));
      for (let k = 0; k < n; k++) pts.push([x1 + ((x2 - x1) * k) / n, y1 + ((y2 - y1) * k) / n]);
    }
    pts.push(path[path.length - 1]);
    let jx = 0;
    let jy = 0;
    return {
      ink,
      width,
      points: pts.map(([x, y], i) => {
        jx = jx * 0.8 + (rand() - 0.5) * 0.7;
        jy = jy * 0.8 + (rand() - 0.5) * 0.7;
        const t = i / Math.max(1, pts.length - 1);
        const p = Math.min(1, 0.35 + 0.55 * Math.sin(Math.PI * Math.min(1, 0.08 + t * 0.92)) + (rand() - 0.5) * 0.12);
        return [+(x + jx).toFixed(1), +(y + jy).toFixed(1), +p.toFixed(2)];
      }),
    };
  }

  function ellipse(cx, cy, rx, ry, from, to, steps) {
    const pts = [];
    for (let i = 0; i <= steps; i++) {
      const a = from + ((to - from) * i) / steps;
      pts.push([cx + Math.cos(a) * rx * (1 + 0.04 * Math.sin(a * 3)), cy + Math.sin(a) * ry]);
    }
    return pts;
  }

  function curve(p0, p1, p2, p3, steps) {
    const pts = [];
    for (let i = 0; i <= steps; i++) {
      const t = i / steps;
      const u = 1 - t;
      pts.push([0, 1].map((k) => u * u * u * p0[k] + 3 * u * u * t * p1[k] + 3 * u * t * t * p2[k] + t * t * t * p3[k]));
    }
    return pts;
  }

  // "Written beside the passage, the same thought keeps its context": a
  // page with the line circled and its note beside it, and a separate
  // notebook crossed out.
  function contextSketch() {
    const rand = seeded(11);
    const strokes = [];
    const draw = (path, ink = "ink", width = 2.4) => strokes.push(handStroke(path, ink, width, rand));
    draw([[44, 26], [226, 22], [230, 278], [46, 282], [43, 34]], "ink", 3.4);
    [190, 206, 184, 200, 170, 204, 0, 196, 208, 178, 194, 150, 120].forEach((end, i) => {
      if (end) draw([[64, 48 + i * 17], [end, 48 + i * 17 + (rand() - 0.5) * 2]]);
    });
    draw([[64, 150], [206, 149]]);
    draw(ellipse(134, 150, 86, 15, -2.75, 3.9, 40), "blue", 3);
    draw(curve([222, 140], [246, 112], [262, 92], [290, 84], 18), "blue", 2.8);
    draw([[277, 73], [292, 84], [278, 95]], "blue", 2.8);
    draw([[302, 64], [372, 62]]);
    draw([[302, 80], [360, 80]]);
    draw([[302, 96], [366, 95]]);
    draw([[302, 112], [338, 112]]);
    draw([[292, 176], [368, 172], [372, 266], [294, 270], [291, 182]], "ink", 2.8);
    [196, 212, 228, 244].forEach((y, i) => draw([[306, y], [[352, 344, 356, 330][i], y]], "ink", 2));
    draw([[282, 166], [382, 280]], "red", 3.6);
    draw([[382, 164], [282, 282]], "red", 3.6);
    return strokes;
  }

  let nodeSeq = 0;
  function tree(text, children = []) {
    nodeSeq += 1;
    return { id: `m${nodeSeq}`, text, children };
  }

  const MAP_COLORS = tree("My color code", [
    tree("Yellow", [tree("the main idea")]),
    tree("Green", [tree("to use in my writing")]),
    tree("Blue", [tree("claims to check"), tree("numbers and dates")]),
    tree("Pink", [tree("lines I love")]),
  ]);

  // Images: flat illustrations standing in for photos (no ids, so they can
  // repeat on a page).
  const ART = {
    room: () => `<svg viewBox="0 0 400 300" role="img" aria-label="A library reading room with arched windows and green lamps">
      <rect width="400" height="300" fill="#e3d5bd"/>
      <rect y="206" width="400" height="94" fill="#9c7a54"/>
      <rect y="200" width="400" height="8" fill="#7a5a38"/>
      <g fill="#bfd9f2"><path d="M34 182V86a38 38 0 0 1 76 0v96z"/><path d="M162 182V74a38 38 0 0 1 76 0v108z"/><path d="M290 182V86a38 38 0 0 1 76 0v96z"/></g>
      <g fill="#e6f1fb"><path d="M34 182V130h76v52z"/><path d="M162 182V130h76v52z"/><path d="M290 182V130h76v52z"/></g>
      <g stroke="#e3d5bd" stroke-width="5"><path d="M72 50v132M34 128h76M200 38v144M162 124h76M328 50v132M290 128h76"/></g>
      <g fill="#fff" opacity=".22"><path d="M34 182h76l70 84H70z"/><path d="M162 182h76l52 84H168z"/><path d="M290 182h76l26 84H300z"/></g>
      <rect x="22" y="222" width="356" height="12" rx="3" fill="#5e3f22"/>
      <rect x="40" y="234" width="9" height="52" fill="#4a3018"/><rect x="351" y="234" width="9" height="52" fill="#4a3018"/>
      <g><rect x="88" y="203" width="4" height="19" fill="#3d3846"/><path d="M72 206c4-14 24-14 28 0z" fill="#26a269"/><rect x="198" y="203" width="4" height="19" fill="#3d3846"/><path d="M182 206c4-14 24-14 28 0z" fill="#26a269"/><rect x="308" y="203" width="4" height="19" fill="#3d3846"/><path d="M292 206c4-14 24-14 28 0z" fill="#26a269"/></g>
      <g fill="#f8e45c" opacity=".55"><path d="M72 206h28l10 16H62z"/><path d="M182 206h28l10 16h-48z"/><path d="M292 206h28l10 16h-48z"/></g>
      <g><rect x="122" y="214" width="26" height="8" rx="1" fill="#a51d2d"/><rect x="236" y="215" width="20" height="7" rx="1" fill="#1a5fb4"/><rect x="258" y="213" width="14" height="9" rx="1" fill="#e5a50a"/></g>
    </svg>`,
    gloss: () => `<svg viewBox="0 0 400 300" role="img" aria-label="A glossed page: the text in the middle, the commentary all around it">
      <rect width="400" height="300" fill="#cdbb98"/>
      <rect x="92" y="16" width="216" height="268" rx="3" fill="#f4ead2"/>
      <g stroke="#8a6d45" stroke-width="2.2" stroke-linecap="round">
        <path d="M106 32h188M106 40h188M106 48h188M106 56h188M106 64h120"/>
        <path d="M106 236h188M106 244h188M106 252h188M106 260h188M106 268h150"/>
        <path d="M106 80h40M106 88h40M106 96h40M106 104h40M106 112h40M106 120h40M106 128h40M106 136h40M106 144h40M106 152h40M106 160h40M106 168h40M106 176h40M106 184h40M106 192h40M106 200h40M106 208h40M106 216h40"/>
        <path d="M254 80h40M254 88h40M254 96h40M254 104h40M254 112h40M254 120h40M254 128h40M254 136h40M254 144h40M254 152h40M254 160h40M254 168h40M254 176h40M254 184h40M254 192h40M254 200h40M254 208h40M254 216h40"/>
      </g>
      <g stroke="#3d3846" stroke-width="4" stroke-linecap="round">
        <path d="M160 84h80M160 98h80M160 112h80M160 126h80M160 140h80M160 154h80M160 168h80M160 182h80M160 196h80M160 210h56"/>
      </g>
      <path d="M160 82v-6" stroke="#a51d2d" stroke-width="6"/>
    </svg>`,
  };
  const art = (key) => (ART[key] ? ART[key]() : "");

  const TODAY = "2026-12-11";

  const ANNOTATIONS = [
    { id: "n1", color: "yellow", date: "2026-11-30",
      quote: "Reading is not only taking in. It is also answering back, and the margin is where the answer goes.",
      blocks: [{ kind: "text", md: "The thesis of the whole essay. Worth reading aloud at the **book club** on Thursday." }] },
    { id: "n2", color: "green", date: "2026-11-30",
      quote: "The text sat in the middle, and the conversation grew around it.",
      blocks: [{ kind: "text", md: "Same layout as the *glossed* law books: the commentary frames the text on all four sides.\n\n- find a good scan of a glossed page\n- compare with a modern annotated edition" }] },
    { id: "n3", color: "purple", date: "2026-11-30",
      quote: "a marvelous proof that the margin was too narrow to contain",
      blocks: [{ kind: "text", md: "Fermat, around 1637, in his copy of Diophantus. The proof took **358 years**." }] },
    { id: "n4", color: "blue", date: "2026-12-03",
      quote: "Written beside the passage, the same thought keeps its context",
      blocks: [
        { kind: "text", md: "This is why my notes app never stuck: the quote and the thought *drift apart*." },
        { kind: "sketch", strokes: contextSketch() },
      ] },
    { id: "n5", color: "pink", date: "2026-12-03",
      quote: "One color for ideas to steal, another for claims to check, a third for lines that are simply beautiful.",
      blocks: [
        { kind: "mindmap", root: MAP_COLORS },
        { kind: "text", md: "Try this for a month, then look back at which colors I really used." },
      ] },
    { id: "n6", color: "yellow", date: "2026-12-03", quote: "A book you have written in is a book you have read.", blocks: [] },
    { id: "n7", color: "green", date: "2026-12-09",
      quote: "a photograph of the place it describes",
      blocks: [
        { kind: "image", art: "room", caption: "The reading room on Castle Street, before the renovation." },
        { kind: "text", md: "The lamps were green, as in every library in the films." },
      ] },
    { id: "n8", color: "blue", date: "2026-12-09", waiting: true,
      quote: "The best margins are quiet until you need them",
      blocks: [{ kind: "text", md: "The design brief for a reading app, in nine words." }] },
    { id: "n9", color: "yellow", date: "2026-12-10", local: true, quote: "who you were when you read it", blocks: [] },
    { id: "x1", color: "yellow", date: "2026-11-28", section: "A crowded edge",
      quote: "Some readers kept commonplace books instead, copying their favorite passages into one volume they carried for years.",
      blocks: [{ kind: "text", md: "Start a commonplace book again? Lectern could be one." }] },
    { id: "x2", color: "green", date: "2026-11-28", section: "Notes that answer back",
      quote: "Annotation software has promised this for decades and rarely delivered.", blocks: [] },
  ];

  const WAITING_TIP = "Waiting to sync with Instapaper";
  const LOCAL_TIP = "Only in Lectern: over the free Instapaper plan’s 5 highlights a month";

  /* =========================================================================
   * Part 3: the page
   * ====================================================================== */

  const $ = (id) => document.getElementById(id);
  const body = $("article-body");
  const ORIGINAL_BODY = body.innerHTML;

  // Widths in px, standing for sp, as in the spec. The panel sits beside the
  // reader from PIN_WIDTH; the notes sit beside the text when the column, its
  // margins, the gap, the notes and the end margin all fit (see layout()).
  // Under MARKER_ROOM of margin, the marker is a slim tab.
  const PIN_WIDTH = 960;
  const MARGIN_NOTE = 264;
  const MARGIN_GAP = 12;
  const MARGIN_END = 24;
  const MARKER_ROOM = 24;

  const state = {
    annotations: ANNOTATIONS,
    empty: false,
    panelOpen: false,
    filterColors: new Set(),
    filterType: "all",
    query: "",
    sort: "reading",
    selected: null,
    hover: null,
    focus: null,
    pending: null,
    reattach: null,
    popoverFor: null,
    lastColor: "yellow",
    editor: null,
    sketchTool: { tool: "pen", ink: "ink", width: 3.2 },
    margin: 24,
    returnTo: null,
    quiet: false,
    seq: 0,
  };
  const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
  const byId = (id) => state.annotations.find((a) => a.id === id);
  const visible = () => (state.empty ? [] : state.annotations);
  const colorName = (id) => COLORS.find((c) => c.id === id).name;
  const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
  function shortDate(iso) {
    if (iso === TODAY) return "Today";
    if (iso === "2026-12-10") return "Yesterday";
    const [, m, d] = iso.split("-").map(Number);
    return `${MONTHS[m - 1].slice(0, 3)} ${d}`;
  }
  function longDate(iso) {
    if (iso === TODAY) return "today";
    const [, m, d] = iso.split("-").map(Number);
    return `${MONTHS[m - 1]} ${d}`;
  }
  // A note that is only a text block, still empty: the editor calls it new.
  const isFresh = (a) => a.blocks.length === 1 && a.blocks[0].kind === "text" && !a.blocks[0].md.trim();
  // Every piece of an annotation in the text, drawn or under a newer one.
  const marksOf = (id) => [...body.querySelectorAll(`.hl[data-annotation="${id}"], .hl[data-under~="${id}"]`)];
  const noteLabel = (a) => `${colorName(a.color)} note on “${a.quote.length > 40 ? `${a.quote.slice(0, 40)}…` : a.quote}”`;

  // --- Keeping the focus ----------------------------------------------------------
  //
  // Redrawing replaces elements, so the focus is remembered as a selector
  // and given to the element that takes the old one's place.

  function focusKey(el) {
    if (!el || el === document.body) return null;
    if (el.id) return `#${el.id}`;
    const attributes = [...el.attributes].filter((a) => a.name.startsWith("data-") && !["data-color", "data-under"].includes(a.name));
    if (!attributes.length) return null;
    const block = el.closest(".block");
    return (block && block !== el ? `.block[data-block="${block.dataset.block}"] ` : "")
      + attributes.map((a) => `[${a.name}="${CSS.escape(a.value)}"]`).join("");
  }

  function refocus(key) {
    if (!key || (document.activeElement && document.activeElement !== document.body)) return;
    const el = document.querySelector(key);
    if (el) el.focus({ preventScroll: true });
  }

  // --- Highlights in the article ------------------------------------------------

  function renderHighlights() {
    const focused = focusKey(document.activeElement);
    body.innerHTML = ORIGINAL_BODY;
    const index0 = textIndex(body);
    const headingAt = [...body.querySelectorAll("h2")]
      .map((h) => ({ text: h.textContent, at: index0.nodes.find((n) => h.contains(n.node)).start }));
    const found = [];
    visible().forEach((a) => {
      const place = findQuote(index0, a.quote, a.pos);
      a.notFound = !place;
      if (!place) return;
      Object.assign(a, place);
      const heading = headingAt.filter((h) => h.at <= a.start).pop();
      a.section = heading ? heading.text : null;
      found.push(a);
    });
    // Cut the text where a highlight starts or ends; each piece takes the
    // newest highlight over it, and remembers the older ones below.
    found.sort((x, y) => x.date.localeCompare(y.date) || state.annotations.indexOf(x) - state.annotations.indexOf(y));
    const cuts = [...new Set(found.flatMap((a) => [a.start, a.end]))].sort((x, y) => x - y);
    const pieces = cuts.slice(1).map((end, i) => ({ start: cuts[i], end, over: found.filter((a) => a.start <= cuts[i] && a.end >= end) }));
    const top = (piece) => piece && piece.over[piece.over.length - 1];
    pieces.forEach((piece, i) => {
      const a = top(piece);
      if (!a) return;
      wrapRange(textIndex(body), piece.start, piece.end, () => {
        const mark = document.createElement("mark");
        mark.className = "hl";
        mark.classList.toggle("joins-start", top(pieces[i - 1]) === a);
        mark.classList.toggle("joins-end", top(pieces[i + 1]) === a);
        mark.dataset.annotation = a.id;
        mark.dataset.color = a.color;
        if (piece.over.length > 1) mark.dataset.under = piece.over.slice(0, -1).map((b) => b.id).join(" ");
        mark.tabIndex = -1;
        mark.setAttribute("aria-description", `${colorName(a.color)} highlight${a.blocks.length ? ", with a note" : ""}`);
        return mark;
      });
    });
    if (state.pending) {
      wrapRange(textIndex(body), state.pending.start, state.pending.end, () => {
        const span = document.createElement("span");
        span.className = "hl-pending";
        return span;
      });
    }
    syncActive();
    refocus(focused);
  }

  // Markers (popover mode) and notes beside the text (margin mode).
  function placeNotes() {
    const article = $("article");
    article.querySelectorAll(".note-marker").forEach((m) => m.remove());
    const notes = $("margin-notes");
    notes.replaceChildren();
    const withNotes = visible().filter((a) => !a.notFound && a.blocks.length).sort((x, y) => x.start - y.start);
    const marginMode = $("reader-layout").classList.contains("margin-mode");
    if (!marginMode) {
      const top0 = article.getBoundingClientRect().top;
      let lastBottom = -Infinity;
      withNotes.forEach((a) => {
        const marks = marksOf(a.id);
        if (!marks.length) return;
        const rect = marks[0].getClientRects()[0];
        let top = rect.top - top0 + rect.height / 2 - 10;
        if (top < lastBottom + 4) top = lastBottom + 4;
        lastBottom = top + 20;
        const marker = document.createElement("button");
        marker.className = "note-marker";
        marker.dataset.color = a.color;
        marker.dataset.marker = a.id;
        marker.style.top = `${Math.round(top)}px`;
        marker.title = "Open the Annotation (Enter)";
        marker.setAttribute("aria-label", noteLabel(a));
        marker.innerHTML = icon("i-note-marker");
        article.append(marker);
      });
    } else {
      const top0 = $("reader-layout").getBoundingClientRect().top;
      let lastBottom = -Infinity;
      withNotes.forEach((a) => {
        const marks = marksOf(a.id);
        if (!marks.length) return;
        const rect = marks[0].getClientRects()[0];
        let top = rect.top - top0 - 2;
        if (top < lastBottom + 14) top = lastBottom + 14;
        const note = document.createElement("div");
        note.className = "margin-note";
        note.setAttribute("role", "button");
        note.tabIndex = 0;
        note.dataset.color = a.color;
        note.dataset.marginNote = a.id;
        note.style.top = `${Math.round(top)}px`;
        note.setAttribute("aria-label", noteLabel(a));
        note.innerHTML = previewHtml(a, art);
        notes.append(note);
        const preview = note.firstElementChild;
        note.classList.toggle("clipped", preview.scrollHeight > preview.clientHeight + 1);
        lastBottom = top + note.offsetHeight;
      });
    }
    syncActive();
  }

  function syncActive() {
    const on = new Set([state.hover, state.focus, state.popoverFor].filter(Boolean));
    document.querySelectorAll(".hl[data-annotation], .note-marker, .margin-note").forEach((el) => {
      const ids = [el.dataset.annotation || el.dataset.marker || el.dataset.marginNote, ...(el.dataset.under || "").split(" ")];
      el.classList.toggle("active", ids.some((id) => on.has(id)));
    });
  }

  // The panel beside or over the reader, and the notes beside the text or
  // in popovers, by the widths of the reader split and the reader.
  function layout() {
    const split = $("reader-split");
    split.classList.toggle("pinned", split.clientWidth >= PIN_WIDTH);
    split.classList.toggle("panel-open", state.panelOpen);
    const margin = state.margin;
    const article = $("article");
    $("shell").style.setProperty("--reader-margin", `${margin}px`);
    article.classList.toggle("tight", margin < MARKER_ROOM);
    const room = $("measure-probe").offsetWidth + margin * 2 + MARGIN_GAP + MARGIN_NOTE + MARGIN_END;
    $("reader-layout").classList.toggle("margin-mode", $("reader-scroll").clientWidth >= room);
    document.querySelectorAll("[data-action='toggle-annotations']").forEach((b) => b.setAttribute("aria-pressed", String(state.panelOpen)));
    placeNotes();
  }

  // --- Popovers at a passage ------------------------------------------------------

  function openAt(id, rect, prefer = "above") {
    Mockup.closePopovers();
    const popover = $(id);
    const area = $("shell").getBoundingClientRect();
    popover.classList.remove("above");
    popover.classList.add("open");
    const width = popover.offsetWidth;
    const height = popover.offsetHeight;
    const above = rect.top - area.top - height - 10;
    const below = rect.bottom - area.top + 10;
    const fitsAbove = above >= 54;
    const fitsBelow = below + height <= area.height - 6;
    const up = (prefer === "above" && fitsAbove) || (!fitsBelow && fitsAbove);
    const line = !up && rect.below ? rect.below : rect;
    const center = line.left + line.width / 2 - area.left;
    // Inside the reader where it fits, so it does not cover the list.
    const pane = $("reader-pane").getBoundingClientRect();
    const from = pane.width >= width + 12 ? pane.left - area.left + 6 : 6;
    const to = pane.width >= width + 12 ? pane.right - area.left - width - 6 : area.width - width - 6;
    const left = Math.max(from, Math.min(center - width / 2, to));
    let top;
    if (up) {
      top = above;
      popover.classList.add("above");
    } else {
      top = Math.min(below, area.height - height - 6);
    }
    popover.style.left = `${Math.round(left)}px`;
    popover.style.top = `${Math.round(top)}px`;
    popover.style.setProperty("--arrow-x", `${Math.round(Math.max(18, Math.min(width - 18, center - left)))}px`);
  }

  // Where a popover points at a passage: above its first line, or below
  // its last line, centered on that line.
  function passageRect(elements) {
    const rects = elements.flatMap((el) => [...el.getClientRects()]);
    const first = rects[0];
    const last = rects[rects.length - 1];
    const span = (ref) => {
      const line = rects.filter((r) => Math.abs(r.top - ref.top) < 4);
      return [Math.min(...line.map((r) => r.left)), Math.max(...line.map((r) => r.right))];
    };
    const [l1, r1] = span(first);
    const [l2, r2] = span(last);
    return { left: l1, right: r1, width: r1 - l1, top: first.top, bottom: last.bottom, height: last.bottom - first.top, below: { left: l2, width: r2 - l2 } };
  }

  // Five buttons that apply a color, or a radio group with the current one.
  function swatchesHtml(current, attr, radio = true) {
    return COLORS.map((c, i) => `<button class="swatch" data-color="${c.id}" ${attr}="${c.id}"${radio ? ` role="radio" aria-checked="${c.id === current}"` : ""} title="${c.name} (${i + 1})" aria-label="${c.name}"></button>`).join("");
  }

  function barButton(action, iconName, name, key) {
    return `<button class="button image" data-bar="${action}" title="${name}${key ? ` (${key})` : ""}" aria-label="${name}">${icon(iconName)}</button>`;
  }

  function openSelectionBar() {
    const bar = $("selection-bar");
    if (state.reattach) {
      bar.innerHTML = `<button class="button suggested" data-bar="reattach">Reattach Here</button><button class="button" data-bar="cancel-reattach">Cancel</button>`;
    } else {
      bar.innerHTML = `<div class="swatches" role="group" aria-label="Highlight Color">${swatchesHtml(null, "data-bar-color", false)}</div><span class="bar-separator"></span>`
        + barButton("note", "i-note", "Add Note", "N") + barButton("copy", "i-edit-copy", "Copy", "Ctrl+C") + barButton("lookup", "i-accessories-dictionary", "Look Up", "D")
        + '<span class="bar-separator"></span>'
        + barButton("quote", "i-quotation", "Copy Quote", "Ctrl+Shift+C") + barButton("web", "i-web-browser", "Search the Web");
    }
    openAt("selection-popover", passageRect([...body.querySelectorAll(".hl-pending")]));
    state.returnTo = { id: null, key: null };
  }

  function openAnnotationPopover(id, anchor) {
    const a = byId(id);
    const marginMode = $("reader-layout").classList.contains("margin-mode");
    const note = $("popover-note");
    const showNote = a.blocks.length && !marginMode;
    note.hidden = !showNote;
    note.dataset.color = a.color;
    note.innerHTML = showNote ? previewHtml(a, art) : "";
    $("annotation-bar").innerHTML = `<div class="swatches" role="radiogroup" aria-label="Highlight Color">${swatchesHtml(a.color, "data-bar-color")}</div><span class="bar-separator"></span>`
      + (a.blocks.length ? barButton("edit", "i-document-edit", "Edit Note", "E") : barButton("note", "i-note", "Add Note", "N"))
      + barButton("copy", "i-edit-copy", "Copy Passage", "Ctrl+C") + barButton("delete", "i-user-trash", "Delete Annotation");
    state.popoverFor = id;
    const rect = anchor && anchor.classList.contains("note-marker") ? anchor.getBoundingClientRect() : passageRect(marksOf(id));
    if (anchor || !state.returnTo || state.returnTo.id !== id) {
      state.returnTo = { id, key: anchor ? `[data-marker="${id}"]` : null };
    }
    openAt("annotation-popover", rect, showNote ? "below" : "above");
    takeFocus(showNote ? note : $("annotation-bar").querySelector("[aria-checked='true']"));
    syncActive();
  }

  // Focus moves on the user's action, not while the page starts.
  function takeFocus(el) {
    if (el && !state.quiet) el.focus({ preventScroll: true });
  }

  function focusAnnotation(id) {
    state.focus = id;
    takeFocus(marksOf(id)[0]);
    syncActive();
  }

  // Closing a popover or the editor gives the focus back to what opened it:
  // the marker, the margin note, the row, or else the highlight.
  function restoreFocus() {
    const back = state.returnTo;
    state.returnTo = null;
    if (!back) return;
    const el = back.key && document.querySelector(back.key);
    if (el && el.getClientRects().length) takeFocus(el);
    else if (back.id && marksOf(back.id).length) focusAnnotation(back.id);
    else takeFocus($("article"));
  }

  function openLookUp() {
    openAt("dictionary-popover", passageRect([...body.querySelectorAll(".hl-pending")]), "below");
    state.returnTo = { id: null, key: null };
    takeFocus($("dictionary-popover").querySelector("[aria-selected='true']"));
  }

  function clearPending() {
    if (!state.pending) return;
    state.pending = null;
    renderHighlights();
    placeNotes();
  }

  // --- The panel ------------------------------------------------------------------

  const TYPES = [
    { id: "all", label: "All Types" },
    { id: "highlights", label: "Highlights Only" },
    { id: "notes", label: "With Notes" },
    "-",
    { id: "text", label: "Text" },
    { id: "image", label: "Images" },
    { id: "sketch", label: "Sketches" },
    { id: "mindmap", label: "Mind Maps" },
  ];

  function matches(a) {
    if (state.filterColors.size && !state.filterColors.has(a.color)) return false;
    const t = state.filterType;
    if (t === "highlights" && a.blocks.length) return false;
    if (t === "notes" && !a.blocks.length) return false;
    if (KINDS[t] && !a.blocks.some((b) => b.kind === t)) return false;
    const q = state.query.trim().toLowerCase();
    if (q && ![a.quote, ...a.blocks.filter((b) => b.kind === "text").map((b) => b.md)].join(" ").toLowerCase().includes(q)) return false;
    return true;
  }

  function thumbHtml(b) {
    if (b.kind === "image" && b.art) return `<div class="block-thumb kind-image">${art(b.art)}</div>`;
    if (b.kind === "sketch" && b.strokes.length) return `<div class="block-thumb kind-sketch">${sketchSvg(b.strokes)}</div>`;
    if (b.kind === "mindmap") return `<div class="block-thumb kind-mindmap">${mindmapSvg(b.root)}</div>`;
    return "";
  }

  const filtering = () => state.filterColors.size > 0 || state.filterType !== "all";
  function noMatchHint() {
    if (!state.query.trim()) return "Try other colors or types.";
    return filtering() ? "Try another search, or other colors and types." : "Try another search.";
  }

  // Why an annotation is not in Instapaper; nothing when it is.
  function syncMark(a) {
    if (a.local) return `<span class="local" role="img" title="${esc(LOCAL_TIP)}" aria-label="${esc(LOCAL_TIP)}">${icon("i-cloud-disabled")}</span>`;
    if (a.waiting) return `<span class="local" role="img" title="${WAITING_TIP}" aria-label="${WAITING_TIP}">${icon("i-mail-send-receive")}</span>`;
    return "";
  }

  function rowHtml(a) {
    const texts = a.blocks.filter((b) => b.kind === "text" && b.md.trim());
    const thumbs = a.blocks.map(thumbHtml).join("");
    const selected = state.selected === a.id;
    const quote = a.notFound ? esc(a.quote) : `<span class="hl" data-color="${a.color}">${esc(a.quote)}</span>`;
    return `<div class="annotation-row${a.notFound ? " not-found" : ""}${state.reattach === a.id ? " reattaching" : ""}" role="option" tabindex="${selected ? 0 : -1}" data-row="${a.id}" data-color="${a.color}" aria-selected="${selected}">
      <div class="quote">${quote}</div>
      ${texts.length ? `<div class="note-text">${markdownLine(texts[0].md)}</div>` : ""}
      ${thumbs ? `<div class="thumbs">${thumbs}</div>` : ""}
      <div class="row-footer"><span class="color-name">${colorName(a.color)}</span><span class="spacer"></span>${state.reattach === a.id ? '<span class="reattaching-label">Reattaching…</span>' : ""}${syncMark(a)}<span class="date">${shortDate(a.date)}</span></div>
      <button class="button flat image small row-menu" data-row-menu="${a.id}" title="Annotation Menu" aria-label="Annotation Menu" aria-haspopup="menu" aria-expanded="false">${icon("i-view-more")}</button>
    </div>`;
  }

  function statusPage(iconName, title, description, action) {
    return `<div class="status-page compact">
      <svg class="icon status-icon" aria-hidden="true"><use href="#${iconName}"/></svg>
      <div class="status-text"><h2 class="status-title">${esc(title)}</h2><p class="status-description">${esc(description)}</p></div>
      ${action ? `<div class="status-actions"><button class="button pill" data-action="${action.id}">${esc(action.label)}</button></div>` : ""}
    </div>`;
  }

  function renderPanel() {
    const focused = focusKey(document.activeElement);
    drawPanel();
    refocus(focused);
  }

  function drawPanel() {
    const all = visible();
    const shown = all.filter(matches);
    $("panel-subtitle").textContent = shown.length < all.length ? `${shown.length} of ${all.length} annotations` : all.length ? plural(all.length, "annotation", "annotations") : "";
    $("color-filter").innerHTML = COLORS.map((c) => `<button class="swatch small" data-color="${c.id}" data-filter-color="${c.id}" aria-pressed="${state.filterColors.has(c.id)}" title="${c.name}" aria-label="${c.name}"></button>`).join("");
    const type = TYPES.find((t) => t.id === state.filterType);
    $("type-label").textContent = type.label;
    $("type-button").classList.toggle("filtered", state.filterType !== "all");
    $("type-menu-items").innerHTML = TYPES.map((t) => (t === "-" ? '<div class="menu-separator"></div>'
      : `<button class="menu-item" role="menuitemradio" data-type="${t.id}" aria-checked="${t.id === state.filterType}"><span class="label">${t.label}</span></button>`)).join("");
    document.querySelectorAll("[data-sort]").forEach((b) => b.setAttribute("aria-checked", String(b.dataset.sort === state.sort)));
    const count = $("row-notes-count");
    count.hidden = !all.length;
    count.lastElementChild.textContent = all.length;

    const list = $("annotation-list");
    $("filter-bar").hidden = !all.length;
    if (!all.length) {
      list.innerHTML = statusPage("i-highlighter", "No Annotations Yet", "Select text to highlight it in a color or add a note to it.");
      return;
    }
    if (!shown.length) {
      list.innerHTML = statusPage("i-edit-find", "No Matching Annotations", noMatchHint(), { id: "clear-filters", label: filtering() ? "Clear Filters" : "Clear Search" });
      return;
    }
    const found = shown.filter((a) => !a.notFound);
    const missing = shown.filter((a) => a.notFound);
    let html = "";
    if (state.sort === "reading") {
      found.sort((x, y) => x.start - y.start);
      let section;
      found.forEach((a) => {
        if (a.section !== section) {
          section = a.section;
          if (section) html += `<div class="list-header" role="presentation">${esc(section)}</div>`;
        }
        html += rowHtml(a);
      });
    } else {
      found.sort((x, y) => y.date.localeCompare(x.date) || x.start - y.start).forEach((a) => { html += rowHtml(a); });
    }
    if (missing.length) {
      html += `<div class="list-header warning" role="presentation">${icon("i-dialog-warning")}<span>Not Found</span></div>`;
      html += '<p class="not-found-note">The text changed since these were made. Reattach each one to a passage, or delete it.</p>';
      html += missing.map(rowHtml).join("");
    }
    list.innerHTML = html;
    if (!list.querySelector(".annotation-row[tabindex='0']")) list.querySelector(".annotation-row").tabIndex = 0;
  }

  // Keys on a focused row. Del acts here alone: in the reader it belongs to
  // the open article (see the spec).
  function rowKey(event, row) {
    const rows = [...$("annotation-list").querySelectorAll(".annotation-row")];
    const at = rows.indexOf(row);
    const id = row.dataset.row;
    const focusRow = (next) => {
      if (!next) return;
      rows.forEach((r) => { r.tabIndex = r === next ? 0 : -1; });
      next.focus();
    };
    switch (event.key) {
      case "ArrowDown": focusRow(rows[at + 1]); break;
      case "ArrowUp": focusRow(rows[at - 1]); break;
      case "Home": focusRow(rows[0]); break;
      case "End": focusRow(rows[rows.length - 1]); break;
      case "Enter": case " ": goToRow(id); break;
      case "e": case "n":
        state.returnTo = { id, key: `[data-row="${id}"]` };
        editAnnotation(id);
        break;
      case "c":
        if (!event.ctrlKey) return false;
        Mockup.toast("Passage copied");
        break;
      case "Delete": deleteRow(id); break;
      case "ContextMenu": openRowMenu(id, row.querySelector(".row-menu")); break;
      default: return false;
    }
    event.preventDefault();
    return true;
  }

  // Delete from the panel: the focus goes to the row that takes its place.
  function deleteRow(id) {
    const rows = () => [...$("annotation-list").querySelectorAll(".annotation-row")];
    const at = rows().findIndex((r) => r.dataset.row === id);
    state.returnTo = null;
    deleteAnnotation(id);
    const left = rows();
    if (!left.length) return;
    const next = left[Math.min(at, left.length - 1)];
    left.forEach((r) => { r.tabIndex = r === next ? 0 : -1; });
    next.focus();
  }

  // Open the editor; an annotation without a note starts one.
  function editAnnotation(id) {
    const a = byId(id);
    if (!a.blocks.length) a.blocks.push({ kind: "text", md: "" });
    openEditor(id, { edit: isFresh(a) ? 0 : null, isNew: isFresh(a) });
  }

  function openRowMenu(id, button) {
    const a = byId(id);
    $("row-menu-swatches").innerHTML = swatchesHtml(a.color, "data-row-color");
    const item = (action, label, accel, cls = "") => `<button class="menu-item${cls}" role="menuitem" data-row-action="${action}" data-id="${id}"><span class="label">${label}</span>${accel ? `<span class="accel">${accel}</span>` : ""}</button>`;
    const sep = '<div class="menu-separator"></div>';
    const edit = item("edit", a.blocks.length ? "Edit Note" : "Add Note", a.blocks.length ? "E" : "N");
    const remove = item("delete", "Delete Annotation", "Del", " destructive");
    $("row-menu-items").innerHTML = a.notFound
      ? item("reattach", "Reattach…") + edit + item("copy", "Copy Passage", "Ctrl+C") + sep + remove
      : edit + item("goto", "Go to Passage", "Enter") + item("copy", "Copy Passage", "Ctrl+C") + item("markdown", "Copy as Markdown") + sep + remove;
    state.returnTo = { id, key: `[data-row="${id}"]` };
    Mockup.openPopover("row-menu", button);
    takeFocus($("row-menu-items").firstElementChild);
  }

  function renderAll() {
    renderHighlights();
    layout();
    renderPanel();
  }

  // --- Actions -----------------------------------------------------------------------

  function createFromPending(color, withNote) {
    const { start, end } = state.pending;
    const quote = textIndex(body).text.slice(start, end);
    state.seq += 1;
    // December already has its five highlights, so a new one stays local.
    const a = { id: `u${state.seq}`, color, date: TODAY, local: true, quote, pos: start, blocks: withNote ? [{ kind: "text", md: "" }] : [] };
    state.annotations.push(a);
    state.lastColor = color;
    state.pending = null;
    Mockup.closePopovers();
    renderAll();
    state.returnTo = { id: a.id, key: null };
    if (withNote) openEditor(a.id, { edit: 0, isNew: true });
    else restoreFocus();
  }

  function setColor(id, color) {
    const a = byId(id);
    a.color = color;
    state.lastColor = color;
    renderAll();
  }

  function deleteAnnotation(id) {
    const index = state.annotations.findIndex((a) => a.id === id);
    const [removed] = state.annotations.splice(index, 1);
    Mockup.closePopovers();
    state.popoverFor = null;
    renderAll();
    Mockup.toast("Annotation deleted", {
      action: "Undo",
      onAction() {
        state.annotations.splice(index, 0, removed);
        renderAll();
      },
    });
  }

  function scrollToAnnotation(id, flash) {
    const marks = marksOf(id);
    if (!marks.length) return;
    const scroll = $("reader-scroll");
    const rect = marks[0].getBoundingClientRect();
    const area = scroll.getBoundingClientRect();
    scroll.scrollTop += rect.top - area.top - Math.min(160, area.height * 0.25);
    if (flash) {
      marks.forEach((m) => {
        m.classList.remove("flash");
        void m.offsetWidth;
        m.classList.add("flash");
      });
    }
  }

  function setPanel(open, { focus = false } = {}) {
    const inside = $("annotations-pane").contains(document.activeElement);
    state.panelOpen = open;
    layout();
    if (open && focus) takeFocus($("annotation-list").querySelector(".annotation-row[tabindex='0']"));
    if (!open && inside) takeFocus([...document.querySelectorAll(".reader-main [data-action='toggle-annotations']")].find((b) => b.getClientRects().length));
  }

  function startReattach(id) {
    state.reattach = id;
    const { quote } = byId(id);
    $("reattach-title").textContent = `Select the new passage for “${quote.length > 48 ? `${quote.slice(0, 48).replace(/[\s,;:.]+\S*$/, "")}…` : quote}”`;
    $("reattach-banner").classList.add("open");
    Mockup.closePopovers();
    state.returnTo = null;
    if (!$("reader-split").classList.contains("pinned")) setPanel(false);
    renderPanel();
    takeFocus($("article"));
  }

  function endReattach() {
    const id = state.reattach;
    state.reattach = null;
    $("reattach-banner").classList.remove("open");
    renderPanel();
    if (state.panelOpen) takeFocus(document.querySelector(`[data-row="${id}"]`));
  }

  function reattachHere() {
    const a = byId(state.reattach);
    const before = { quote: a.quote, pos: a.pos };
    const { start, end } = state.pending;
    a.quote = textIndex(body).text.slice(start, end);
    a.pos = start;
    state.pending = null;
    endReattach();
    Mockup.closePopovers();
    renderAll();
    scrollToAnnotation(a.id, true);
    Mockup.toast("Annotation reattached", {
      action: "Undo",
      onAction() {
        Object.assign(a, before);
        renderAll();
      },
    });
  }

  function annotationMarkdown(a) {
    const quote = `> ${a.quote}`;
    const notes = a.blocks.map((b) => (b.kind === "text" ? b.md : `![${KINDS[b.kind].name}](${b.kind}.png)`)).join("\n\n");
    return notes ? `${quote}\n\n${notes}` : quote;
  }

  // --- The note editor --------------------------------------------------------------

  function openEditor(id, options = {}) {
    if (options.from || !state.returnTo || state.returnTo.id !== id) state.returnTo = { id, key: options.from || null };
    Mockup.closePopovers();
    state.popoverFor = null;
    state.editor = { id, edit: null, isNew: !!options.isNew, mm: null, typing: null, caption: null, undo: [], redo: [] };
    $("editor-host").hidden = false;
    setBackgroundInert(true);
    if (options.edit !== null && options.edit !== undefined) editText(options.edit);
    else {
      renderEditor();
      takeFocus($("editor-content").querySelector("[data-edit-text], .mindmap-node, [data-sketch], [data-caption]") || document.querySelector("[data-add-block]"));
    }
  }

  // The dialog is modal: the focus stays in it.
  function setBackgroundInert(inert) {
    [...$("shell").children].forEach((el) => {
      if (!el.matches(".dialog-host, .popover, .toast-overlay")) el.inert = inert;
    });
  }

  function closeEditor() {
    const ed = state.editor;
    if (!ed) return;
    commitEdits();
    const a = byId(ed.id);
    if (a) a.blocks = a.blocks.filter((b) => !(b.kind === "text" && !b.md.trim()));
    $("editor-host").hidden = true;
    setBackgroundInert(false);
    state.editor = null;
    Mockup.closePopovers();
    if (document.activeElement) document.activeElement.blur();
    renderAll();
    restoreFocus();
  }

  // --- One history for the note ---------------------------------------------------
  //
  // A step is the whole note before a change: its color and its blocks, maps
  // and strokes included. Typing has its own finer history, which comes
  // first while the text is being edited; leaving the text makes it one step.

  const copyOf = (a) => ({ color: a.color, blocks: structuredClone(a.blocks) });

  function remember(before = copyOf(byId(state.editor.id))) {
    const ed = state.editor;
    ed.undo.push(before);
    ed.redo = [];
    syncHistory();
  }

  function syncHistory() {
    const ed = state.editor;
    $("editor-undo").disabled = !(ed.undo.length || (ed.typing && ed.typing.undo.length));
    $("editor-redo").disabled = !(ed.redo.length || (ed.typing && ed.typing.redo.length));
  }

  function commitTyping() {
    const ed = state.editor;
    const typing = ed.typing;
    ed.typing = null;
    ed.edit = null;
    if (typing && typing.before.blocks[typing.block].md !== byId(ed.id).blocks[typing.block].md) remember(typing.before);
  }

  // Finish whatever is being typed, before another change.
  function commitEdits() {
    const ed = state.editor;
    if (ed.typing) {
      const { block } = ed.typing;
      commitTyping();
      refreshBlock(block);
    }
    const node = document.querySelector("#editor-content .mindmap-node[contenteditable='true']");
    if (node && ed.mm && ed.mm.editing) mmCommit(node);
    ed.caption = null;
  }

  function stepHistory(redo) {
    const ed = state.editor;
    const typing = ed.typing;
    if (typing) {
      const from = redo ? typing.redo : typing.undo;
      if (from.length) {
        const block = byId(ed.id).blocks[typing.block];
        const el = document.querySelector(`[data-source="${typing.block}"]`);
        (redo ? typing.undo : typing.redo).push({ md: block.md, caret: caretOffset(el) ?? block.md.length });
        const step = from.pop();
        block.md = step.md;
        el.innerHTML = markdownSource(step.md);
        setCaret(el, step.caret);
        return syncHistory();
      }
    }
    commitEdits();
    const from = redo ? ed.redo : ed.undo;
    if (!from.length) return refreshEditorFocus(0);
    const a = byId(ed.id);
    const now = copyOf(a);
    (redo ? ed.undo : ed.redo).push(now);
    Object.assign(a, from.pop());
    ed.mm = null;
    if (now.color !== a.color) renderAll();
    const changed = a.blocks.findIndex((b, i) => JSON.stringify(b) !== JSON.stringify(now.blocks[i]));
    refreshEditorFocus(changed === -1 ? a.blocks.length - 1 : changed);
  }

  // Redraw the note with the focus in the block that changed.
  function refreshEditorFocus(i) {
    renderEditor();
    const block = document.querySelector(`#editor-content .block[data-block="${i}"]`);
    takeFocus((block && (block.querySelector("[data-edit-text], .mindmap-node, [data-sketch], [data-caption]") || block.querySelector("button:not(:disabled)"))) || document.querySelector("[data-add-block]"));
    if (block && !state.quiet) block.scrollIntoView({ block: "nearest" });
  }

  function syncNote(a) {
    if (a.local) return `${icon("i-cloud-disabled")}<span>${esc(LOCAL_TIP)}.</span>`;
    if (a.waiting) return `${icon("i-mail-send-receive")}<span>${WAITING_TIP}.</span>`;
    const others = [...new Set(a.blocks.filter((b) => b.kind !== "text").map((b) => KINDS[b.kind].name.toLowerCase()))];
    if (!others.length) return "";
    const list = others.length > 1 ? `${others.slice(0, -1).join(", ")} and ${others[others.length - 1]}` : others[0];
    return `${icon("i-cloud-disabled")}<span>Text syncs with Instapaper; the ${list} ${others.length > 1 ? "stay" : "stays"} in Lectern.</span>`;
  }

  function blockBodyHtml(b, i) {
    const ed = state.editor;
    if (b.kind === "text") {
      if (ed.edit === i) {
        return `<div class="md-editor"><div class="md-source" contenteditable="true" spellcheck="true" role="textbox" aria-multiline="true" aria-label="Text, in Markdown" data-placeholder="Write in Markdown" data-source="${i}">${markdownSource(b.md)}</div></div>`;
      }
      return `<div class="md" role="button" tabindex="0" data-edit-text="${i}" title="Edit Text" aria-label="Edit Text">${b.md.trim() ? markdown(b.md) : '<p class="dimmed">Empty text</p>'}</div>`;
    }
    if (b.kind === "image") {
      if (!b.art) {
        return `<div class="drop-zone">${icon("i-insert-image", "icon large")}<p>Drop an image here or paste one</p><button class="button pill" data-choose-image="${i}">Choose Image…</button></div>`;
      }
      return `<figure><div class="picture">${art(b.art)}</div><div class="caption-row"><label class="entry"><input type="text" value="${esc(b.caption || "")}" placeholder="Add a caption" aria-label="Caption" data-caption="${i}"></label><button class="button" data-choose-image="${i}">Replace…</button></div></figure>`;
    }
    if (b.kind === "sketch") {
      const t = state.sketchTool;
      const inks = [["ink", "Ink"], ["blue", "Blue"], ["red", "Red"], ["green", "Green"]];
      const widths = [[2, "Thin", 4], [3.2, "Medium", 6], [5.5, "Thick", 9]];
      return `<div class="sketch-tools">
          <div class="toggle-group" role="group" aria-label="Tool">
            <button data-tool="pen" aria-pressed="${t.tool === "pen"}" title="Pen (P)" aria-label="Pen">${icon("i-draw")}</button>
            <button data-tool="eraser" aria-pressed="${t.tool === "eraser"}" title="Eraser (E)" aria-label="Eraser">${icon("i-eraser")}</button>
          </div>
          <span class="bar-separator"></span>
          <div class="swatches ink-swatches" role="group" aria-label="Ink">${inks.map(([id, name]) => `<button class="swatch small ink-swatch" data-ink="${id}" aria-pressed="${t.ink === id}" title="${name}" aria-label="${name}"></button>`).join("")}</div>
          <span class="bar-separator"></span>
          <div class="toggle-group" role="group" aria-label="Width">${widths.map(([w, name, px]) => `<button data-width="${w}" aria-pressed="${t.width === w}" title="${name}" aria-label="${name}"><span class="width-dot" style="width: ${px}px; height: ${px}px"></span></button>`).join("")}</div>
        </div>
        <div class="sketch-canvas${t.tool === "eraser" ? " erasing" : ""}" data-sketch="${i}" tabindex="0" role="img" aria-label="Sketch canvas">${sketchSvg(b.strokes, "Sketch")}</div>`;
    }
    if (b.kind === "mindmap") {
      return `<div class="mindmap-tools">
          <button class="button flat image small" data-mm="child" data-block-index="${i}" title="Add Child (Tab)" aria-label="Add Child">${icon("i-mind-map-add-child")}</button>
          <button class="button flat image small" data-mm="sibling" data-block-index="${i}" title="Add Sibling (Enter)" aria-label="Add Sibling">${icon("i-mind-map-add-sibling")}</button>
          <button class="button flat image small" data-mm="delete" data-block-index="${i}" title="Delete Node (Del)" aria-label="Delete Node">${icon("i-list-remove")}</button>
          <span class="spacer"></span>
          <span class="hint">Drag a node onto another to move it</span>
        </div>
        <div class="mindmap" data-mindmap="${i}" role="tree" aria-label="Mind map"><div class="mindmap-stage"></div></div>`;
    }
    return "";
  }

  function blockHtml(b, i, count) {
    const kind = KINDS[b.kind];
    return `<section class="block ${b.kind}-block" data-block="${i}" aria-label="${kind.name}">
      <div class="block-header">
        <span class="kind">${icon(kind.icon)}<span>${kind.name}</span></span>
        <button class="button flat image small" data-block-move="-1" title="Move Up (Alt+Up)" aria-label="Move Up"${i === 0 ? " disabled" : ""}>${icon("i-go-up")}</button>
        <button class="button flat image small" data-block-move="1" title="Move Down (Alt+Down)" aria-label="Move Down"${i === count - 1 ? " disabled" : ""}>${icon("i-go-down")}</button>
        <button class="button flat image small" data-block-delete title="Delete Block" aria-label="Delete Block">${icon("i-user-trash")}</button>
      </div>
      <div class="block-body">${blockBodyHtml(b, i)}</div>
    </section>`;
  }

  function renderEditor() {
    const focused = focusKey(document.activeElement);
    const ed = state.editor;
    const a = byId(ed.id);
    const scroll = $("editor-scroll");
    const keep = scroll.scrollTop;
    $("editor-subtitle").textContent = ed.isNew ? "New note" : `Added ${longDate(a.date)}`;
    const sync = syncNote(a);
    const notFound = a.notFound
      ? `<div class="sync-note" style="color: var(--warning-color); opacity: 1">${icon("i-dialog-warning")}<span>This passage is no longer in the text.</span></div><button class="button" data-row-action="reattach" data-id="${a.id}">Reattach…</button>`
      : sync ? `<div class="sync-note">${sync}</div>` : "";
    $("editor-content").innerHTML = `
      <div class="editor-passage" data-color="${a.color}">
        <blockquote class="quote">${esc(a.quote)}</blockquote>
        <div class="passage-tools">
          <div class="swatches" role="radiogroup" aria-label="Highlight Color">${swatchesHtml(a.color, "data-editor-color")}</div>
          ${notFound}
        </div>
      </div>
      <div class="blocks" data-color="${a.color}">${a.blocks.map((b, i) => blockHtml(b, i, a.blocks.length)).join("")
        || '<p class="md-hint">Add a block below: text, an image, a sketch or a mind map.</p>'}</div>`;
    scroll.scrollTop = keep;
    mountMindmaps();
    syncHistory();
    refocus(focused);
  }

  function refreshBlock(i) {
    const focused = focusKey(document.activeElement);
    const section = document.querySelector(`#editor-content .block[data-block="${i}"] > .block-body`);
    if (!section) return renderEditor();
    section.innerHTML = blockBodyHtml(byId(state.editor.id).blocks[i], i);
    mountMindmaps();
    refocus(focused);
  }

  // Open a text block's source, with its own typing history.
  function editText(i) {
    commitEdits();
    const ed = state.editor;
    ed.edit = i;
    ed.typing = { block: i, before: copyOf(byId(ed.id)), undo: [], redo: [] };
    renderEditor();
    focusSource(i);
  }

  function focusSource(i) {
    const source = document.querySelector(`[data-source="${i}"]`);
    if (!source) return;
    source.focus({ preventScroll: true });
    setCaret(source, source.textContent.length);
    source.closest(".block").scrollIntoView({ block: "nearest" });
  }

  function caretOffset(el) {
    const sel = window.getSelection();
    if (!sel.rangeCount || !el.contains(sel.anchorNode)) return null;
    const range = sel.getRangeAt(0);
    const before = document.createRange();
    before.selectNodeContents(el);
    before.setEnd(range.endContainer, range.endOffset);
    return before.toString().length;
  }

  function setCaret(el, offset) {
    const index = textIndex(el);
    const sel = window.getSelection();
    const range = document.createRange();
    const hit = index.nodes.find((n) => offset <= n.start + n.node.data.length) || index.nodes[index.nodes.length - 1];
    if (hit) range.setStart(hit.node, Math.min(offset - hit.start, hit.node.data.length));
    else range.setStart(el, 0);
    range.collapse(true);
    sel.removeAllRanges();
    sel.addRange(range);
  }

  // Typing: keep the text, redraw the syntax, put the caret back.
  function onSourceInput(el) {
    const i = Number(el.dataset.source);
    const block = byId(state.editor.id).blocks[i];
    const text = el.innerText.replace(/\n$/, "");
    const offset = caretOffset(el);
    const { typing } = state.editor;
    if (typing && text !== block.md) {
      typing.undo.push({ md: block.md, caret: Math.max(0, (offset ?? text.length) - Math.max(0, text.length - block.md.length)) });
      typing.redo = [];
    }
    block.md = text;
    el.innerHTML = markdownSource(text);
    if (offset !== null) setCaret(el, offset);
    syncHistory();
  }

  function wrapSelection(el, mark, close = mark) {
    const sel = window.getSelection();
    if (!sel.rangeCount) return;
    const range = sel.getRangeAt(0);
    const before = document.createRange();
    before.selectNodeContents(el);
    before.setEnd(range.startContainer, range.startOffset);
    const start = before.toString().length;
    const end = start + range.toString().length;
    const text = el.textContent;
    const next = text.slice(0, start) + mark + text.slice(start, end) + close + text.slice(end);
    el.textContent = next;
    onSourceInput(el);
    setCaret(el, end + mark.length + close.length);
  }

  // --- Sketch drawing ------------------------------------------------------------------

  let drawing = null;

  function sketchPoint(canvas, event) {
    const rect = canvas.getBoundingClientRect();
    const x = ((event.clientX - rect.left) / rect.width) * SKETCH_W;
    const y = ((event.clientY - rect.top) / rect.height) * SKETCH_H;
    // A mouse reports 0.5 while pressed: a steady middle pressure.
    const p = event.pointerType === "mouse" ? 0.5 : event.pressure || 0.5;
    return [+x.toFixed(1), +y.toFixed(1), +p.toFixed(2)];
  }

  function eraseAt(block, [x, y]) {
    const before = block.strokes.length;
    block.strokes = block.strokes.filter((s) => !s.points.some(([px, py]) => Math.hypot(px - x, py - y) < 9));
    return block.strokes.length !== before;
  }

  function onSketchDown(event, canvas) {
    const i = Number(canvas.dataset.sketch);
    const block = byId(state.editor.id).blocks[i];
    canvas.setPointerCapture(event.pointerId);
    const eraser = state.sketchTool.tool === "eraser" || event.button === 5 || (event.pointerType === "pen" && event.buttons === 32);
    commitEdits();
    remember();
    drawing = { canvas, block, i, eraser, stroke: null, erased: false };
    if (eraser) {
      if (eraseAt(block, sketchPoint(canvas, event))) drawing.erased = true;
      if (drawing.erased) canvas.querySelector(".strokes").innerHTML = strokesMarkup(block.strokes);
      return;
    }
    const stroke = { ink: state.sketchTool.ink, width: state.sketchTool.width, points: [sketchPoint(canvas, event)] };
    block.strokes.push(stroke);
    drawing.stroke = stroke;
    drawing.path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    drawing.path.setAttribute("class", "stroke");
    drawing.path.dataset.ink = stroke.ink;
    canvas.querySelector(".strokes").append(drawing.path);
    drawing.path.setAttribute("d", strokePath(stroke));
  }

  function onSketchMove(event) {
    if (!drawing) return;
    const events = event.getCoalescedEvents ? event.getCoalescedEvents() : [event];
    if (drawing.eraser) {
      if (events.filter((e) => eraseAt(drawing.block, sketchPoint(drawing.canvas, e))).length) {
        drawing.erased = true;
        drawing.canvas.querySelector(".strokes").innerHTML = strokesMarkup(drawing.block.strokes);
      }
      return;
    }
    events.forEach((e) => {
      const point = sketchPoint(drawing.canvas, e);
      const last = drawing.stroke.points[drawing.stroke.points.length - 1];
      if (Math.hypot(point[0] - last[0], point[1] - last[1]) > 1.2) drawing.stroke.points.push(point);
    });
    drawing.path.setAttribute("d", strokePath(drawing.stroke));
  }

  function onSketchUp() {
    // An eraser that met no stroke changed nothing: no step to undo.
    if (drawing.eraser && !drawing.erased) state.editor.undo.pop();
    drawing = null;
    syncHistory();
  }

  // --- Mind map editing -------------------------------------------------------------------

  function findParent(root, id) {
    let found = null;
    eachNode(root, (node, parent) => {
      if (node.id === id) found = parent;
    });
    return found;
  }

  function findNode(root, id) {
    let found = null;
    eachNode(root, (node) => {
      if (node.id === id) found = node;
    });
    return found;
  }

  function mountMindmaps() {
    document.querySelectorAll("#editor-content [data-mindmap]").forEach((host) => {
      const i = Number(host.dataset.mindmap);
      const block = byId(state.editor.id).blocks[i];
      const mm = state.editor.mm && state.editor.mm.block === i ? state.editor.mm : null;
      const stage = host.querySelector(".mindmap-stage");
      const nodes = [];
      eachNode(block.root, (n) => nodes.push(n));
      stage.innerHTML = `<svg aria-hidden="true"></svg>${nodes.map((n) => `<div class="mindmap-node${n === block.root ? " root" : ""}${mm && mm.node === n.id ? " selected" : ""}" data-node="${n.id}" role="treeitem" tabindex="${(mm ? mm.node === n.id : n === block.root) ? 0 : -1}" aria-selected="${!!(mm && mm.node === n.id)}">${esc(mm && mm.node === n.id && mm.draft ? mm.draft : n.text)}</div>`).join("")}`;
      const els = new Map([...stage.querySelectorAll(".mindmap-node")].map((el) => [el.dataset.node, el]));
      const size = layoutTree(block.root, (n) => ({ w: els.get(n.id).offsetWidth, h: els.get(n.id).offsetHeight }));
      const pad = 18;
      let links = "";
      eachNode(block.root, (node, parent) => {
        const el = els.get(node.id);
        el.style.left = `${Math.round(node._x + pad)}px`;
        el.style.top = `${Math.round(node._y + pad)}px`;
        if (parent) links += `<path class="mindmap-link" d="${linkPath(parent, node, pad)}"/>`;
      });
      stage.style.width = `${Math.ceil(size.width + pad * 2)}px`;
      stage.style.height = `${Math.ceil(size.height + pad * 2)}px`;
      stage.firstElementChild.innerHTML = links;
      if (mm && mm.editing) {
        const el = els.get(mm.node);
        el.contentEditable = "true";
        el.focus();
        const range = document.createRange();
        range.selectNodeContents(el);
        if (mm.draft) range.collapse(false);
        const sel = window.getSelection();
        sel.removeAllRanges();
        sel.addRange(range);
      } else if (mm && document.activeElement && host.closest(".dialog").contains(document.activeElement) && mm.focus) {
        els.get(mm.node).focus();
        mm.focus = false;
      }
    });
  }

  function mmSelect(i, nodeId, extra = {}) {
    state.editor.mm = { block: i, node: nodeId, editing: false, focus: true, ...extra };
    refreshBlock(i);
    const el = document.querySelector(`[data-mindmap="${i}"] [data-node="${nodeId}"]`);
    if (el && !extra.editing) el.focus();
  }

  // Keep what was typed on a node. A new node left empty goes away, with the
  // step that added it, and the node it was added from is selected again.
  function mmCommit(el) {
    const mm = state.editor.mm;
    const { root } = byId(state.editor.id).blocks[mm.block];
    const node = findNode(root, mm.node);
    const text = el.textContent.trim();
    mm.editing = false;
    if (!text && mm.fresh) return mmDropFresh(root, node);
    if (text && text !== node.text) {
      if (!mm.fresh) remember();
      node.text = text;
    }
    mm.fresh = false;
    mm.draft = null;
  }

  function mmDropFresh(root, node) {
    const parent = findParent(root, node.id);
    parent.children = parent.children.filter((c) => c !== node);
    state.editor.undo.pop();
    const { block, from } = state.editor.mm;
    state.editor.mm = { block, node: from, editing: false, focus: true };
    syncHistory();
  }

  function mmAdd(i, as) {
    const block = byId(state.editor.id).blocks[i];
    const mm = state.editor.mm && state.editor.mm.block === i ? state.editor.mm : { node: block.root.id };
    const node = findNode(block.root, mm.node) || block.root;
    remember();
    const fresh = tree("");
    if (as === "child" || node === block.root) node.children.push(fresh);
    else {
      const parent = findParent(block.root, node.id);
      parent.children.splice(parent.children.indexOf(node) + 1, 0, fresh);
    }
    mmSelect(i, fresh.id, { editing: true, fresh: true, from: node.id });
  }

  function mmDelete(i) {
    const block = byId(state.editor.id).blocks[i];
    const mm = state.editor.mm;
    if (!mm || mm.block !== i || mm.node === block.root.id) return;
    remember();
    const parent = findParent(block.root, mm.node);
    parent.children = parent.children.filter((c) => c.id !== mm.node);
    mmSelect(i, parent.id);
  }

  function mmKey(event, host) {
    const i = Number(host.dataset.mindmap);
    const block = byId(state.editor.id).blocks[i];
    const mm = state.editor.mm && state.editor.mm.block === i ? state.editor.mm : null;
    const el = event.target.closest(".mindmap-node");
    if (mm && mm.editing && el) {
      if (event.key === "Enter" || event.key === "Tab") {
        event.preventDefault();
        mmCommit(el);
        if (event.key === "Tab") mmAdd(i, "child");
        else mmSelect(i, state.editor.mm.node);
      } else if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        // Esc gives the node its old text back; a new node goes away.
        mm.editing = false;
        mm.draft = null;
        if (mm.fresh) mmDropFresh(block.root, findNode(block.root, mm.node));
        mmSelect(i, state.editor.mm.node);
      }
      return;
    }
    const current = findNode(block.root, mm ? mm.node : block.root.id);
    const parent = findParent(block.root, current.id);
    const siblings = parent ? parent.children : [current];
    const at = siblings.indexOf(current);
    const go = (node) => { if (node) { event.preventDefault(); mmSelect(i, node.id); } };
    switch (event.key) {
      case "Tab":
        // Shift+Tab leaves the map; so does Ctrl+Tab in GTK.
        if (event.shiftKey || event.ctrlKey) return;
        event.preventDefault();
        mmAdd(i, "child");
        break;
      case "Enter": event.preventDefault(); mmAdd(i, "sibling"); break;
      case "Delete": case "Backspace": event.preventDefault(); mmDelete(i); break;
      case "ArrowLeft": go(parent); break;
      case "ArrowRight": go(current.children[0]); break;
      case "ArrowUp": go(siblings[at - 1]); break;
      case "ArrowDown": go(siblings[at + 1]); break;
      case "F2": event.preventDefault(); mmSelect(i, current.id, { editing: true }); break;
      default:
        if (event.key.length === 1 && !event.ctrlKey && !event.altKey && !event.metaKey) {
          event.preventDefault();
          mmSelect(i, current.id, { editing: true, draft: event.key });
        }
    }
  }

  // Drag a node onto another: it becomes that node's last child.
  let mmDrag = null;

  function onMindmapDown(event, nodeEl) {
    if (nodeEl.isContentEditable) return;
    const host = nodeEl.closest("[data-mindmap]");
    mmDrag = { host, id: nodeEl.dataset.node, x: event.clientX, y: event.clientY, moved: false, el: nodeEl, target: null };
  }

  function onMindmapMove(event) {
    if (!mmDrag) return;
    if (!mmDrag.moved && Math.hypot(event.clientX - mmDrag.x, event.clientY - mmDrag.y) < 5) return;
    mmDrag.moved = true;
    mmDrag.el.classList.add("dragging");
    mmDrag.el.style.transform = `translate(${event.clientX - mmDrag.x}px, ${event.clientY - mmDrag.y}px)`;
    mmDrag.el.style.pointerEvents = "none";
    const under = document.elementFromPoint(event.clientX, event.clientY);
    const target = under && under.closest(".mindmap-node");
    mmDrag.host.querySelectorAll(".drop-target").forEach((n) => n.classList.remove("drop-target"));
    const block = byId(state.editor.id).blocks[Number(mmDrag.host.dataset.mindmap)];
    const dragged = findNode(block.root, mmDrag.id);
    mmDrag.target = null;
    if (target && target.dataset.node !== mmDrag.id && !findNode(dragged, target.dataset.node) && dragged !== block.root) {
      target.classList.add("drop-target");
      mmDrag.target = target.dataset.node;
    }
  }

  function onMindmapUp() {
    if (!mmDrag) return;
    const drag = mmDrag;
    mmDrag = null;
    const i = Number(drag.host.dataset.mindmap);
    if (!drag.moved) {
      const mm = state.editor.mm;
      if (mm && mm.block === i && mm.node === drag.id) mmSelect(i, drag.id, { editing: true });
      else mmSelect(i, drag.id);
      return;
    }
    const block = byId(state.editor.id).blocks[i];
    if (drag.target) {
      remember();
      const node = findNode(block.root, drag.id);
      const parent = findParent(block.root, drag.id);
      parent.children = parent.children.filter((c) => c !== node);
      findNode(block.root, drag.target).children.push(node);
    }
    mmSelect(i, drag.id);
  }

  function addBlock(kind) {
    commitEdits();
    remember();
    const a = byId(state.editor.id);
    const blocks = a.blocks;
    if (kind === "text") blocks.push({ kind, md: "" });
    if (kind === "image") blocks.push({ kind, art: null, caption: "" });
    if (kind === "sketch") blocks.push({ kind, strokes: [] });
    if (kind === "mindmap") blocks.push({ kind, root: tree(a.quote.split(" ").slice(0, 4).join(" ").replace(/[.,:;]$/, "")) });
    const i = blocks.length - 1;
    if (kind === "text") return editText(i);
    if (kind === "mindmap") state.editor.mm = { block: i, node: blocks[i].root.id, editing: false, focus: true };
    renderEditor();
    const section = document.querySelector(`#editor-content .block[data-block="${i}"]`);
    if (section) section.scrollIntoView({ block: "nearest" });
    takeFocus(section.querySelector(".mindmap-node, [data-sketch], [data-choose-image]"));
  }

  function moveBlock(i, step) {
    commitEdits();
    const blocks = byId(state.editor.id).blocks;
    const j = i + step;
    if (j < 0 || j >= blocks.length) return;
    remember();
    [blocks[i], blocks[j]] = [blocks[j], blocks[i]];
    state.editor.mm = null;
    renderEditor();
    const section = document.querySelector(`#editor-content .block[data-block="${j}"]`);
    takeFocus(section.querySelector(`[data-block-move="${step}"]:not(:disabled)`) || section.querySelector("[data-block-move]:not(:disabled)"));
    section.scrollIntoView({ block: "nearest" });
  }

  function deleteBlock(i) {
    commitEdits();
    remember();
    const { blocks } = byId(state.editor.id);
    blocks.splice(i, 1);
    state.editor.mm = null;
    refreshEditorFocus(Math.min(i, blocks.length - 1));
  }

  // --- The color specimen (mockup only) --------------------------------------------------

  function renderSpecimen() {
    const backgrounds = ["Light", "Sepia", "Dark", "Black"];
    let html = '<p>The five colors on the reading backgrounds. System takes Light in the light style and Dark in the dark one. Under each sample: the contrast of the text on the highlight, then of the highlight on the page, from the colors the browser draws.</p>';
    html += `<div class="specimen-head"><span></span>${COLORS.map((c) => `<span data-color="${c.id}"><span class="dot"></span>${c.name}</span>`).join("")}</div>`;
    backgrounds.forEach((name) => {
      html += `<div class="specimen-row"><span class="bg-name">${name}</span>${COLORS.map((c) => `<div class="specimen-cell reader-bg" data-bg="${name.toLowerCase()}"><span class="sample"><mark class="hl" data-color="${c.id}">lines that are simply beautiful</mark></span><span class="ratios"></span></div>`).join("")}</div>`;
    });
    $("specimen-content").innerHTML = html;
    $("specimen-content").querySelectorAll(".specimen-cell").forEach((cell) => {
      const page = parseColor(getComputedStyle(cell).backgroundColor);
      const text = parseColor(getComputedStyle(cell).color);
      const fill = over(parseColor(getComputedStyle(cell.querySelector(".hl")).backgroundColor), page);
      cell.querySelector(".ratios").textContent = `Text ${contrast(over(text, fill), fill).toFixed(1)}:1\nPage ${contrast(fill, page).toFixed(2)}:1`;
      cell.querySelector(".ratios").style.whiteSpace = "pre-line";
    });
  }

  // --- Events -------------------------------------------------------------------------

  // A new selection in the article, by pointer or, with caret browsing
  // (F7), by keyboard: it opens when Shift is released.
  function takeSelection() {
    const sel = window.getSelection();
    if (!sel.rangeCount || sel.isCollapsed) return;
    const range = sel.getRangeAt(0);
    if (!body.contains(range.commonAncestorContainer)) return;
    const offsets = rangeOffsets(range, body);
    if (!offsets) return;
    window.setTimeout(() => {
      sel.removeAllRanges();
      state.pending = offsets;
      state.popoverFor = null;
      renderHighlights();
      placeNotes();
      openSelectionBar();
    }, 0);
  }

  document.addEventListener("pointerup", (event) => {
    if (drawing) onSketchUp();
    if (mmDrag) onMindmapUp();
    if (event.target.closest("#reader-layout")) takeSelection();
  });

  document.addEventListener("keyup", (event) => {
    if (event.key === "Shift" && !state.editor) takeSelection();
  });

  // The highlight with the focus is the one ] and [ go on from.
  document.addEventListener("focusin", (event) => {
    const mark = event.target.closest && event.target.closest("#article-body .hl");
    const ids = mark ? [mark.dataset.annotation, ...(mark.dataset.under || "").split(" ")] : [];
    if (!ids.includes(state.focus)) state.focus = ids[0] || null;
    syncActive();
  });

  document.addEventListener("pointermove", (event) => {
    onSketchMove(event);
    onMindmapMove(event);
  });

  document.addEventListener("pointerdown", (event) => {
    const canvas = event.target.closest("[data-sketch]");
    if (canvas) {
      event.preventDefault();
      canvas.focus({ preventScroll: true });
      onSketchDown(event, canvas);
      return;
    }
    const node = event.target.closest(".mindmap-node");
    if (node) onMindmapDown(event, node);
  });

  document.addEventListener("pointerover", (event) => {
    const el = event.target.closest(".hl[data-annotation], .note-marker, .margin-note, .annotation-row");
    const id = el ? el.dataset.annotation || el.dataset.marker || el.dataset.marginNote || el.dataset.row : null;
    if (id !== state.hover) {
      state.hover = id;
      syncActive();
    }
  });

  document.addEventListener("click", (event) => {
    const t = event.target;
    const keepPending = t.closest("#selection-popover, #dictionary-popover");
    if (state.pending && !keepPending) clearPending();
    if (!t.closest("#annotation-popover") && state.popoverFor && !t.closest(".hl, .note-marker")) {
      state.popoverFor = null;
      syncActive();
    }

    const action = t.closest("[data-action]");
    if (action) {
      const name = action.dataset.action;
      if (name === "find") return Mockup.toast("The reader mockup has Find in Article");
      if (name === "toggle-annotations") return setPanel(!state.panelOpen);
      if (name === "close-annotations") return setPanel(false);
      if (name === "back") return Mockup.shell.back();
      if (name === "cancel-reattach") return endReattach();
      if (name === "open-specimen") {
        $("specimen-host").hidden = false;
        return renderSpecimen();
      }
      if (name === "close-specimen") return void ($("specimen-host").hidden = true);
      if (name === "toggle-empty") {
        state.empty = !state.empty;
        action.setAttribute("aria-checked", String(state.empty));
        return renderAll();
      }
      if (name === "clear-filters") {
        state.filterColors.clear();
        state.filterType = "all";
        state.query = "";
        $("panel-search-input").value = "";
        renderPanel();
        return takeFocus($("annotation-list").querySelector(".annotation-row"));
      }
      if (name === "open-entry") return Mockup.toast("Entry opened in the browser");
      if (name === "close-editor") return closeEditor();
      if (name === "copy-all") return Mockup.toast("Annotations copied as Markdown");
      if (name === "export") return Mockup.toast("Annotations exported to Markdown");
      if (name === "copy-note") return Mockup.toast("Note copied as Markdown");
      if (name === "goto-passage") {
        const id = state.editor.id;
        state.returnTo = null;
        closeEditor();
        scrollToAnnotation(id, true);
        return focusAnnotation(id);
      }
      if (name === "delete-from-editor") {
        const id = state.editor.id;
        closeEditor();
        return deleteAnnotation(id);
      }
    }

    // The annotation bar (selection, highlight, reattach).
    const barColor = t.closest("[data-bar-color]");
    if (barColor) {
      if (state.pending) return createFromPending(barColor.dataset.barColor, false);
      if (state.popoverFor) {
        const id = state.popoverFor;
        setColor(id, barColor.dataset.barColor);
        return openAnnotationPopover(id);
      }
    }
    const bar = t.closest("[data-bar]");
    if (bar) {
      const act = bar.dataset.bar;
      if (act === "note" && state.pending) return createFromPending(state.lastColor, true);
      if (["copy", "quote", "web"].includes(act)) {
        Mockup.closePopovers();
        clearPending();
        state.popoverFor = null;
        restoreFocus();
        return Mockup.toast({ copy: "Passage copied", quote: "Quote copied", web: "Search opened in the browser" }[act]);
      }
      if (act === "lookup") return openLookUp();
      if (act === "reattach") return reattachHere();
      if (act === "cancel-reattach") {
        Mockup.closePopovers();
        clearPending();
        return endReattach();
      }
      const id = state.popoverFor;
      if (act === "edit" || (act === "note" && id)) return editAnnotation(id);
      if (act === "delete") {
        state.returnTo = null;
        deleteAnnotation(id);
        return takeFocus($("article"));
      }
    }
    const dict = t.closest("[data-dict]");
    if (dict) {
      document.querySelectorAll("[data-dict]").forEach((b) => ["aria-pressed", "aria-selected"].forEach((n) => b.setAttribute(n, String(b === dict))));
      document.querySelectorAll("[data-dict-page]").forEach((p) => p.classList.toggle("active", p.dataset.dictPage === dict.dataset.dict));
      $("dict-source").textContent = dict.dataset.dict === "dictionary" ? "From Wiktionary, in English" : "From Wikipedia, in English";
      return;
    }
    if (t.closest("#popover-note")) return openEditor(state.popoverFor);

    // The reader.
    const marker = t.closest("[data-marker]");
    if (marker) return openAnnotationPopover(marker.dataset.marker, marker);
    const marginNote = t.closest("[data-margin-note]");
    if (marginNote) {
      const id = marginNote.dataset.marginNote;
      return openEditor(id, { from: `[data-margin-note="${id}"]` });
    }
    const mark = t.closest(".hl[data-annotation]");
    if (mark && window.getSelection().isCollapsed) {
      if (state.reattach) return;
      state.returnTo = null;
      return openAnnotationPopover(mark.dataset.annotation);
    }

    // The panel.
    const filterColor = t.closest("[data-filter-color]");
    if (filterColor) {
      const c = filterColor.dataset.filterColor;
      if (state.filterColors.has(c)) state.filterColors.delete(c);
      else state.filterColors.add(c);
      return renderPanel();
    }
    const type = t.closest("[data-type]");
    if (type) {
      state.filterType = type.dataset.type;
      renderPanel();
      return takeFocus($("type-button"));
    }
    const sort = t.closest("[data-sort]");
    if (sort) {
      state.sort = sort.dataset.sort;
      return renderPanel();
    }
    if (t.closest("#panel-search-button")) {
      const open = !$("panel-search").classList.contains("open");
      $("panel-search").classList.toggle("open", open);
      $("panel-search-button").setAttribute("aria-pressed", String(open));
      if (open) $("panel-search-input").focus();
      else {
        state.query = "";
        $("panel-search-input").value = "";
        renderPanel();
      }
      return;
    }
    const rowMenu = t.closest("[data-row-menu]");
    if (rowMenu) return openRowMenu(rowMenu.dataset.rowMenu, rowMenu);
    const rowColor = t.closest("[data-row-color]");
    if (rowColor) {
      const id = $("row-menu-items").querySelector("[data-id]").dataset.id;
      setColor(id, rowColor.dataset.rowColor);
      $("row-menu-swatches").innerHTML = swatchesHtml(rowColor.dataset.rowColor, "data-row-color");
      return;
    }
    const rowAction = t.closest("[data-row-action]");
    if (rowAction) {
      const id = rowAction.dataset.id;
      const act = rowAction.dataset.rowAction;
      if (act === "edit") return editAnnotation(id);
      if (act === "goto") return goToRow(id);
      if (act === "copy" || act === "markdown") {
        restoreFocus();
        return Mockup.toast(act === "copy" ? "Passage copied" : "Annotation copied as Markdown");
      }
      if (act === "delete") return deleteRow(id);
      if (act === "reattach") {
        if (state.editor) closeEditor();
        return startReattach(id);
      }
    }
    const row = t.closest("[data-row]");
    if (row) return goToRow(row.dataset.row);

    // The editor.
    const editorColor = t.closest("[data-editor-color]");
    if (editorColor) {
      commitEdits();
      remember();
      setColor(state.editor.id, editorColor.dataset.editorColor);
      return renderEditor();
    }
    const add = t.closest("[data-add-block]");
    if (add) return addBlock(add.dataset.addBlock);
    const move = t.closest("[data-block-move]");
    if (move) return moveBlock(Number(move.closest(".block").dataset.block), Number(move.dataset.blockMove));
    const del = t.closest("[data-block-delete]");
    if (del) return deleteBlock(Number(del.closest(".block").dataset.block));
    const rendered = t.closest("[data-edit-text]");
    if (rendered && !t.closest("a")) return editText(Number(rendered.dataset.editText));
    const choose = t.closest("[data-choose-image]");
    if (choose) {
      commitEdits();
      remember();
      const block = byId(state.editor.id).blocks[Number(choose.dataset.chooseImage)];
      block.art = block.art === "gloss" ? "room" : "gloss";
      if (!block.caption && block.art === "gloss") block.caption = "A glossed page: the text in the middle, the commentary around it.";
      return refreshBlock(Number(choose.dataset.chooseImage));
    }
    const tool = t.closest("[data-tool]");
    if (tool) {
      state.sketchTool.tool = tool.dataset.tool;
      return refreshSketches();
    }
    const ink = t.closest(".ink-swatch");
    if (ink) {
      state.sketchTool.ink = ink.dataset.ink;
      return refreshSketches();
    }
    const width = t.closest("[data-width]");
    if (width) {
      state.sketchTool.width = Number(width.dataset.width);
      return refreshSketches();
    }
    if (t.closest("#editor-undo")) return stepHistory(false);
    if (t.closest("#editor-redo")) return stepHistory(true);
    const mmButton = t.closest("[data-mm]");
    if (mmButton) {
      const i = Number(mmButton.dataset.blockIndex);
      if (mmButton.dataset.mm === "delete") return mmDelete(i);
      return mmAdd(i, mmButton.dataset.mm);
    }
    if (t.closest(".dialog-host") && !t.closest(".dialog")) {
      if (t.closest("#editor-host")) closeEditor();
      else $("specimen-host").hidden = true;
    }
  });

  function refreshSketches() {
    const blocks = byId(state.editor.id).blocks;
    blocks.forEach((b, i) => { if (b.kind === "sketch") refreshBlock(i); });
  }

  // Beside the reader the focus stays on the row, to go on down the list;
  // over it the panel closes and the focus goes to the passage.
  function goToRow(id) {
    state.selected = id;
    renderPanel();
    if (byId(id).notFound) return;
    scrollToAnnotation(id, true);
    if (!$("reader-split").classList.contains("pinned")) {
      setPanel(false);
      focusAnnotation(id);
    }
  }

  // The notes beside the text move with it.
  document.addEventListener("mockup:reading", () => layout());

  document.addEventListener("input", (event) => {
    if (event.target.matches("[data-source]")) onSourceInput(event.target);
    if (event.target.matches("[data-caption]")) {
      const i = Number(event.target.dataset.caption);
      if (state.editor.caption !== i) remember();
      state.editor.caption = i;
      byId(state.editor.id).blocks[i].caption = event.target.value;
    }
    if (event.target.id === "panel-search-input") {
      state.query = event.target.value;
      renderPanel();
    }
  });

  // A text block goes back to rendered when the focus leaves it.
  document.addEventListener("focusout", (event) => {
    const source = event.target.closest && event.target.closest("[data-source]");
    if (source && state.editor && state.editor.edit === Number(source.dataset.source)) {
      if (event.relatedTarget && source.contains(event.relatedTarget)) return;
      const i = state.editor.edit;
      commitTyping();
      window.setTimeout(() => { if (state.editor && state.editor.edit !== i) refreshBlock(i); }, 0);
    }
    const node = event.target.closest && event.target.closest(".mindmap-node[contenteditable='true']");
    if (node && state.editor && state.editor.mm && state.editor.mm.editing && node.dataset.node === state.editor.mm.node) {
      mmCommit(node);
      const i = state.editor.mm.block;
      window.setTimeout(() => { if (state.editor) refreshBlock(i); }, 0);
    }
  });

  // The note's shortcuts, from any block, a map node included. Returns
  // whether the key was one.
  function editorKey(event) {
    const key = event.key.toLowerCase();
    const block = event.target.closest(".block");
    const typingNode = event.target.matches(".mindmap-node[contenteditable='true'], input");
    if (event.altKey && !event.ctrlKey && (key === "arrowup" || key === "arrowdown") && block) {
      moveBlock(Number(block.dataset.block), key === "arrowup" ? -1 : 1);
      return true;
    }
    if (event.ctrlKey && event.shiftKey && { t: 1, p: 1, s: 1, m: 1 }[key]) {
      addBlock({ t: "text", p: "image", s: "sketch", m: "mindmap" }[key]);
      return true;
    }
    if (event.ctrlKey && key === "z" && !typingNode) {
      stepHistory(event.shiftKey);
      return true;
    }
    if (block && block.matches(".sketch-block") && !event.ctrlKey && !event.altKey && (key === "p" || key === "e")) {
      state.sketchTool.tool = key === "p" ? "pen" : "eraser";
      refreshSketches();
      takeFocus(block.querySelector("[data-sketch]"));
      return true;
    }
    return false;
  }

  // In the capture phase, so it sees an open popover before mockup.js
  // closes it on Esc.
  document.addEventListener("keydown", (event) => {
    const key = event.key;
    const inEditor = state.editor && event.target.closest && event.target.closest("#editor-host");
    const mindmap = event.target.closest && event.target.closest("[data-mindmap]");
    if (inEditor && editorKey(event)) return event.preventDefault();
    if (mindmap && state.editor && (key !== "Escape" || (state.editor.mm && state.editor.mm.editing))) return mmKey(event, mindmap);
    if ((key === "Enter" || key === " ") && event.target.matches && event.target.matches("[role='button']:not(button)")) {
      event.preventDefault();
      return event.target.click();
    }
    const source = event.target.closest && event.target.closest("[data-source]");
    if (source && event.ctrlKey && ["b", "i"].includes(key.toLowerCase())) {
      event.preventDefault();
      return wrapSelection(source, key.toLowerCase() === "b" ? "**" : "*");
    }
    if (source && event.ctrlKey && key.toLowerCase() === "k") {
      event.preventDefault();
      return wrapSelection(source, "[", "](https://)");
    }
    if (source && key === "Enter") {
      event.preventDefault();
      document.execCommand("insertText", false, "\n");
      return;
    }

    if (key === "Escape") {
      if (document.querySelector(".popover.open")) {
        clearPending();
        state.popoverFor = null;
        const trigger = document.querySelector("[data-popover][aria-expanded='true']");
        if (trigger) takeFocus(trigger);
        else restoreFocus();
        return syncActive();
      }
      if (!$("specimen-host").hidden) return void ($("specimen-host").hidden = true);
      if (state.editor) return closeEditor();
      if (state.reattach) return endReattach();
      if (state.panelOpen && !$("reader-split").classList.contains("pinned")) return setPanel(false);
      return;
    }
    if (event.ctrlKey && event.shiftKey && key.toLowerCase() === "a") {
      event.preventDefault();
      return setPanel(!state.panelOpen, { focus: true });
    }
    if (event.ctrlKey && !event.shiftKey && key.toLowerCase() === "f" && !state.editor) {
      event.preventDefault();
      return Mockup.toast("The reader mockup has Find in Article");
    }
    if (inEditor) return;
    if (event.target.matches("input, textarea, [contenteditable='true']")) return;

    const row = event.target.closest && event.target.closest(".annotation-row");
    if (row && event.target === row && rowKey(event, row)) return;

    // The bar's keys, while it is open.
    const barOpen = $("selection-popover").classList.contains("open") || $("annotation-popover").classList.contains("open");
    if (barOpen && /^[1-5]$/.test(key)) {
      const color = COLORS[Number(key) - 1].id;
      if (state.pending && !state.reattach) return createFromPending(color, false);
      if (state.popoverFor) {
        const id = state.popoverFor;
        setColor(id, color);
        return openAnnotationPopover(id);
      }
    }
    // The focus stays in the text; Tab goes into the bar.
    if (key === "Tab" && state.pending && !event.target.closest(".popover")) {
      event.preventDefault();
      return takeFocus($("selection-bar").querySelector("button"));
    }
    if (barOpen && event.ctrlKey && key.toLowerCase() === "c") {
      const button = document.querySelector(`.popover.open [data-bar="${event.shiftKey ? "quote" : "copy"}"]`);
      if (!button) return;
      event.preventDefault();
      return button.click();
    }
    if (barOpen && state.pending && !state.reattach && !event.ctrlKey) {
      if ("nhd".includes(key)) event.preventDefault();
      if (key === "n") return createFromPending(state.lastColor, true);
      if (key === "h") return createFromPending(state.lastColor, false);
      if (key === "d") return openLookUp();
    }
    if ($("annotation-popover").classList.contains("open") && state.popoverFor) {
      if (key === "e" || key === "n") {
        event.preventDefault();
        return editAnnotation(state.popoverFor);
      }
    }
    // Next and previous annotation in the reader.
    if (key === "]" || key === "[") {
      const order = visible().filter((a) => !a.notFound).sort((x, y) => x.start - y.start);
      if (!order.length) return;
      // From the focused highlight, or from the top of the page in sight.
      let at = order.findIndex((a) => a.id === state.focus);
      if (at === -1) {
        const top = $("reader-scroll").getBoundingClientRect().top;
        const first = order.findIndex((a) => marksOf(a.id)[0].getBoundingClientRect().top >= top);
        at = (first === -1 ? order.length : first) - (key === "]" ? 1 : 0);
      }
      const next = order[(at + (key === "]" ? 1 : -1) + order.length) % order.length];
      scrollToAnnotation(next.id, true);
      return focusAnnotation(next.id);
    }
    if (key === "Enter" && state.focus && (event.target === document.body || event.target.closest(".hl"))) {
      event.preventDefault();
      return openAnnotationPopover(state.focus);
    }
    if (event.altKey && key === "ArrowLeft") Mockup.shell.back();
  }, true);

  // Layout follows the widths of the reader split and the reader.
  const observer = new ResizeObserver(() => layout());
  observer.observe($("reader-split"));
  observer.observe($("reader-scroll"));

  // Reading progress.
  $("reader-scroll").addEventListener("scroll", () => {
    const el = $("reader-scroll");
    const max = el.scrollHeight - el.clientHeight;
    $("reader-progress").style.width = `${((max > 0 ? el.scrollTop / max : 0) * 100).toFixed(1)}%`;
  });

  /* --- Start, from the URL ----------------------------------------------------------- */

  function selectPhrase(phrase) {
    const index = textIndex(body);
    const found = findQuote(index, phrase);
    if (found) state.pending = found;
  }

  (function start() {
    const p = Mockup.params;
    if (p.get("state") === "empty") {
      state.empty = true;
      document.querySelector("[data-action='toggle-empty']").setAttribute("aria-checked", "true");
    }
    if (p.get("margins")) state.margin = Math.max(12, Math.min(72, Number(p.get("margins"))));
    if (p.get("background")) Mockup.setReadingBackground(p.get("background"));
    if (p.get("panel") === "open") state.panelOpen = true;
    if (p.get("filter")) p.get("filter").split(",").forEach((c) => state.filterColors.add(c));
    if (p.get("type")) state.filterType = p.get("type");
    if (p.get("sidebar") === "hidden") Mockup.shell.setSidebar(false);
    if (p.get("sidebar") === "open") Mockup.shell.setSidebar(true);
    if (p.get("page") === "list") Mockup.shell.showContent(false);
    if (p.get("page") === "sections") {
      Mockup.shell.showContent(false);
      Mockup.shell.showItems(false);
    }
    if (p.get("select")) selectPhrase("A circle around a name means look this up.");
    if (p.get("lookup")) selectPhrase("marginalia");
    if (p.get("active")) state.hover = p.get("active");
    renderAll();

    state.quiet = true;
    if (p.get("reattach")) startReattach(p.get("reattach"));
    function fromUrl() {
      layout();
      if (p.get("scroll")) {
        const scroll = $("reader-scroll");
        const id = p.get("scroll");
        if (byId(id)) scrollToAnnotation(id, false);
        else scroll.scrollTop = Number(id) * (scroll.scrollHeight - scroll.clientHeight);
        scroll.dispatchEvent(new Event("scroll"));
      }
      if (p.get("panel-scroll") === "end") $("panel-scroll").scrollTop = $("panel-scroll").scrollHeight;
      if (p.get("note")) openAnnotationPopover(p.get("note"));
      if (p.get("select")) openSelectionBar();
      if (p.get("lookup")) openLookUp();
      if (p.get("row-menu")) {
        const button = document.querySelector(`[data-row-menu="${p.get("row-menu")}"]`);
        if (button) {
          button.scrollIntoView({ block: "nearest" });
          openRowMenu(p.get("row-menu"), button);
        }
      }
      if (p.get("editor")) {
        const edit = p.get("edit");
        openEditor(p.get("editor"), { edit: edit === null ? null : Number(edit) });
        if (p.get("editor-scroll")) $("editor-scroll").scrollTop = Number(p.get("editor-scroll"));
      }
      if (p.get("specimen")) {
        $("specimen-host").hidden = false;
        renderSpecimen();
      }
    }

    window.addEventListener("load", () => {
      fromUrl();
      state.quiet = false;
      // Once more with the fonts in place, if nothing happened meanwhile.
      if (document.fonts) document.fonts.ready.then(() => {
        layout();
        state.quiet = true;
        if (p.get("note") && state.popoverFor === p.get("note")) openAnnotationPopover(p.get("note"));
        if (p.get("select") && state.pending) openSelectionBar();
        state.quiet = false;
      });
    });
  })();
})();
