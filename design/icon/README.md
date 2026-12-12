<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Lectern app icon options

Three options for Lectern's definitive app icon (TAR-027), in the style of the
GNOME Circle apps. Each one has a full-color icon on GNOME's 128 px grid and a
16 px symbolic icon. All were drawn by hand for Lectern, as plain SVG, and
nothing was copied from another app or icon set. At the design approval
(TAR-029), on 2026-12-12, Ricardo picked **option A, the lectern** (DEC-061).
It is in `data/icons/` since TAR-061, with a Devel variant that has stripes on
the stand, in the place of the provisional icon from TAR-006.

![Every option at 128, 64, 32 and 16 px, with its symbolic icon, on a light and a dark background](preview.png)

## Files

- `option-a.svg`, `option-a-symbolic.svg`: option A, the lectern.
- `option-b.svg`, `option-b-symbolic.svg`: option B, the book cradle.
- `option-c.svg`, `option-c-symbolic.svg`: option C, the reading easel.
- `preview.png`: the preview sheet. It shows each option at 128, 64, 32 and
  16 px, its symbolic icon at 16 and 32 px, and both 16 px renderings enlarged
  four times, on `#fafafa` and `#242424`, the light and dark GNOME window
  colors. On the dark background the symbolic icons are white, as GTK
  recolors them with the text color.
- `preview.sh`: rebuilds `preview.png`. It needs ImageMagick 7 on the host and
  always runs `rsvg-convert`, the renderer GTK uses, inside the GNOME 51 SDK,
  so the sheet comes out the same on every machine.

## How they follow the GNOME guidelines

- **Base shapes.** The HIG defers to the App Icon Preview template, which is
  not installed here. The base shapes were therefore measured from a few
  GNOME Circle icons rather than taken from the template: a 104 px square from
  12 to 116 and a 112 × 88 landscape, both with their bottom at y = 116, and an
  88 × 112 portrait ending at y = 120. Option A fits the square (104 × 96), B
  the landscape (108 × 84) and C the portrait (88 × 106). All three sit on
  y = 116. TAR-061 compared option A with the template itself, from App Icon
  Preview's repository: the base shapes are these.
- **Grid.** Only the stands' main outlines sit on even coordinates, the 2 px
  grid of the template: A's base, column, desk edges and ledge, B's cradle,
  and C's plate, page, lip and legs. The rest uses odd or fractional
  coordinates: the books (their curved pages, edges and covers), the text
  lines, C's highlight and the rounded corners of A's desk and B's feet.
- **Perspective.** Each object is seen from the front with its top face
  showing. Each solid part (A's ledge and base, B's cradle, C's lip) has a
  front profile at the bottom, 4 px tall and darker than the face above it.
- **Light from above.** Top faces are lighter, and the top edges carry a 2 px
  highlight. Gradients appear only on curved surfaces: the pages curving into
  the gutter and A's round column. Nothing casts a shadow outside the
  silhouette.
- **Palette and detail.** Every color comes from the GNOME palette. There is
  no text: the lines on the pages are plain bars. They become a soft texture at
  32 px, so no option depends on them.
- **Symbolic icons.** Each is a single filled path, `fill="#2e3436"`, with no
  strokes and no perspective, aligned to the pixel grid. Main features are
  2 px; the only 1 px details are option C's text lines, which are cut out of
  the page. Each keeps its color icon's metaphor.
- **Dock check.** Each option was compared at 64 and 32 px against real GNOME
  app icons (Files, Papers, Foliate, Wike, Cauldron, Image Viewer, Calculator
  and Komikku), on a dark dash and on a light background. That image is not
  committed, because other apps' artwork cannot go under this repository's
  license annotation.

## Option A: Lectern

A wooden lectern with an open book on its slanted desk and a red ribbon
hanging over the ledge, standing on a round column and a base. It says the
app's name literally: the stand gives the shape, the book says reading. It
continues the provisional icon from TAR-006, redrawn on GNOME's 128 px canvas
with proper proportions, profiles and highlights.

- **Palette:** brown `#cdab8f`, `#b5835a`, `#986a44`, `#865e3c` and `#63452c`
  for the wood; `#ffffff`, `#f6f5f4`, `#deddda` and `#c0bfbc` for the pages;
  blue `#1a5fb4` for the cover; red `#e01b24` for the ribbon, with `#a51d2d`
  where it folds.
- **Symbolic:** the open book on the desk's ledge, the column and the base,
  like a T on a foot.
- **Strengths at small sizes:** its silhouette is unique; no other icon in the
  dock check is a stand with a book on it. At 32 px the book, desk, column and
  base are all distinct. At 16 px the symbolic still reads as a stand holding
  a book.
- **Weaknesses at small sizes:** at 16 px the full-color icon shrinks the
  column and base to a few pixels and reads more as "a book on a table". The
  wood browns are mid-dark, so the ledge and base lose some contrast on a dark
  background. The open space under the desk makes it look a little lighter
  than square neighbours.

## Option B: Book cradle

An open book resting in a book cradle: a blue stand with a V-shaped top that
holds the book open, standing on two feet. The cradle is the oldest form of
reading stand. The pages fan up from the gutter, with a red cover edge and a
yellow ribbon.

- **Palette:** blue `#62a0ea` for the top faces of the wings, `#3584e4` for
  the front and `#1a5fb4` for the profile; `#ffffff`, `#f6f5f4`, `#deddda` and
  `#c0bfbc` for the pages, with a 2 px `#c0bfbc` edge so that they do not melt
  into a light background; red `#c01c28` for the cover; yellow `#f6d32d` for
  the ribbon.
- **Symbolic:** the fanned book on a bench with two feet. The V of the cradle
  is gone because at 16 px every V-topped version read as a face or a bow tie.
- **Strengths at small sizes:** it is the boldest of the three. On dark
  backgrounds the large white book on saturated blue reads down to 16 px, and
  on light ones the pages' grey edge keeps the book's outline at 64 and 32 px.
  Its wide, solid silhouette has the most weight in a dock. Blue is GNOME's own
  accent.
- **Weaknesses at small sizes:** Foliate and Wike, two reading apps, also show
  an open book from the front. In a row of reading apps, B says "book app" more
  than "Lectern". Only the cradle tells it apart, and the cradle fades first at
  16 px. On light backgrounds at 16 px the white pages turn faint even with
  their edge, and the top half of the silhouette nearly goes. The symbolic
  simplifies the cradle into a bench, so it shares less with its color icon
  than A's or C's symbolic does.

## Option C: Reading easel

An article page with a title, lines of text and a yellow highlight, on a small
purple reading easel with a lip and two legs. It is about what Lectern reads
besides books (articles and documents, all converted to Markdown) and about
its annotations. The easel is the stand.

- **Palette:** purple `#c061cb` for the highlights, `#9141ac` for the plate,
  `#813d9c` for the lip and `#613583` for the profile and the legs; `#ffffff`
  for the page, `#3d3846` for the title, `#c0bfbc` and `#9a9996` for the text;
  yellow `#f6d32d` for the highlight.
- **Symbolic:** a page with three lines, the middle one thicker for the
  highlight, on the easel's lip and legs.
- **Strengths at small sizes:** it is the only option about documents and
  annotations rather than books. Purple and yellow are complementary, so the
  highlight stays visible at 32 px and even at 16 px. The portrait page is
  clear at every size.
- **Weaknesses at small sizes:** a page on an easel can also suggest a
  presentation, a whiteboard or a recipe stand. Below 32 px the legs vanish
  and leave a framed page. At 16 px a page with lines is a common document
  glyph, so this symbolic is the least distinctive of the three.

## Recommendation

Option A, the lectern.

- **It is the name.** A lectern is a reading stand. The HIG asks first for a
  simple metaphor with a clear link to the app's name, and A is the most direct
  and memorable one.
- **Its silhouette is its own.** In the dock check nothing else has its shape,
  while B looks like a sibling of Foliate and Wike, and C's symbolic looks like
  any document icon.
- **It holds up where it is seen.** The HIG says app icons are typically
  viewed at 64 px and can scale down to 32 px. A is clear at both sizes. At
  small sizes and in the special contexts where GNOME uses the symbolic icon,
  A's symbolic still reads as a lectern.
- **It keeps continuity.** It refines the provisional icon that the app
  already ships, so the identity does not change twice.
- **Its tone fits.** Warm wood and paper suit a calm, distraction-free reading
  app.

B is the runner-up if a bold, colorful silhouette matters most. C is the choice
if the icon should speak of articles and annotations more than books.

## Decided with Ricardo

- **Option A, the lectern**, as it is drawn (2026-12-12, DEC-061). B and C stay here
  as a record.
- **In the app** (TAR-061): `io.github.paivaricardo.Lectern.svg` and
  `io.github.paivaricardo.Lectern-symbolic.svg` are option A with nothing changed,
  and `io.github.paivaricardo.Lectern.Devel.svg` is the same drawing with stripes
  over the stand.
