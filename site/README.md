# Website source and publishing

`site/` contains the authored landing-page template, styles, scripts and assets. User documentation is authored only in Markdown under `docs/` and `docs/fr/`; the publisher renders those files into `dist-site/`. Do not maintain a second handwritten HTML copy of a guide.

## Build and preview

The publisher and local preview use the Python standard library (Python 3.9 or later). No package installation or network request is needed.

```sh
python3 tools/build_site_tests.py
python3 tools/build-site.py --check
python3 tools/preview-site.py
```

Open <http://127.0.0.1:4174/> for French or <http://127.0.0.1:4174/en/> for English. The documentation starts at `/docs/fr/` and `/docs/en/`; `/docs/` is an explicit language chooser. Serve `dist-site/` rather than opening the source template with `file://`.

`dist-site/` is generated and ignored. Edit `site/`, the Markdown sources or the documentation manifests, then rebuild. The `--output` option accepts a fresh output directory; the default is `dist-site/`. The publisher refuses to replace authored repository directories.

Generated home and documentation pages version their local scripts and styles by content, so browsers load changed assets after a rebuild without requiring a cache reset.

## Documentation catalog

`docs/site-manual-cli.json`, `docs/site-server-dsp.json` and any further `docs/site-*.json` manifest declare the published pages. Each entry provides:

- `slug`: stable, lowercase URL path without `.html`, for example `cli/query`;
- `section`: `manual`, `cli`, `server`, `mcp`, `compatibility` or `dsp`; `compatibility` is the dedicated **Compatible Aède** section for client developers;
- `title` and `description`: English and French metadata;
- `source`: the English and French Markdown paths;
- optional `command` and `group`: command label and sidebar category;
- optional `explainer`: an interactive DSP illustration identifier.
- optional `generated`: `project-statistics` for the statistics page, with exactly one `<!-- project-statistics -->` marker in each authored translation.

`docs/site-project.json` registers the generated project statistics and client specification. The statistics text explains the measurement rules; its tables are rendered from fresh source measurements. The publisher never maintains numeric claims in authored Markdown. To include exact per-crate Rust counts and the complete total alongside the rounded TU headline, supply a compiled test inventory:

```sh
python3 tools/project_stats_tests.py
python3 tools/project-stats.py --tests --all-tests --output target/project-stats.json
python3 tools/build-site.py --check --project-stats target/project-stats.json
```

The complete inventory builds existing workspace library/binary and integration test harnesses offline, then lists their registered/ignored cases and Cargo doctests without executing test bodies. Each crate and the project total distinguish unit, integration and documentation cases; ignored and registered totals remain explicit. `--tests` alone remains a unit-only inventory. It requires the normal Cargo/native build prerequisites and already fetched dependencies. A stale Rust/Cargo fingerprint is refused. Without `--project-stats`, source tables remain current and the active-TU display is explicitly unavailable; no count is inferred from test attributes. The [statistics guide](../docs/manual/project-statistics.md) defines inclusions, exclusions and feature/platform provenance. Both the Site workflow and `tools/check.sh` generate an inventory before publishing the tables.

Commit statistics count only commits reachable from the captured local `HEAD`, including merges. Their public display uses the same strict rounded lower bound as TUs. A shallow checkout explicitly leaves the project total unavailable, as does absent or unreadable Git history. The build never fetches history; the Site workflow requests a complete checkout with `fetch-depth: 0`. Reused test inventories supply only test data: source and commit metrics are always measured again.

The sibling sites retain dated Markdown and JSON snapshots without requiring this checkout for their independent builds. An optional maintenance command reuses the same authored-source and complete-HEAD counting helpers (including `.js`, `.mjs` and `.cjs`):

```sh
python3 tools/publish-sibling-statistics.py --root ../phemios --project phemios
python3 tools/publish-sibling-statistics.py --root ../FlacCompagnon --project flaccompagnon
```

The snapshot states its roots, timestamp and HEAD; source totals include local working-tree edits, while commit totals do not. It does not invent a successful-test count. Rebuild the sibling website from its retained sources after refreshing the snapshot. This command neither builds Apps nor fetches/pushes Git history.

The publisher also includes the existing user-facing topic references without copying their text. When a reference has no French translation, its French navigation page explicitly labels the article as English and marks the article language accordingly. Engineering and design links continue to open the corresponding versioned repository source. Relative links between published Markdown sources are rewritten to the selected locale, with fragments preserved or mapped to corresponding translated headings.

The DSP sample-rate guide distinguishes original DSD clocks, listening PCM and negotiated output; its native-effects guide separates command ramps, volume smoothing, limiter lookahead and bounded buffering.

Translated topic references preserve their original English heading fragments as empty `<div id="original-fragment" data-legacy-anchor></div>` anchors before the translated headings. Keep those anchors when editing so that existing deep links continue to resolve. The website and repository documentation checks validate these explicit IDs.

The first Markdown H1 supplies the article title fragment; manifest metadata supplies its displayed title. Headings use stable GitHub-style IDs, including duplicate suffixes. Supported authored Markdown includes ATX/setext headings, fenced and indented code, paragraphs, nested ordered/unordered and task lists, blockquotes, GFM tables, inline code/emphasis/strikethrough, inline/reference links, images, autolinks and repository-authored HTML such as `details`/`summary`. This renderer is intended only for trusted documentation in the repository, never for visitor input. It is not an HTML sanitizer or a complete CommonMark implementation.

The dedicated **MCP — AI assistants** section is registered in `docs/site-mcp.json`: overview/profiles, installation, and commands/playback/troubleshooting. The original `server/mcp` URL remains stable while moving into this navigation section; its Markdown is not duplicated. Maintain both languages and the CLI-versus-Phémios player boundary together.

## Homepage

`site/index.html` is the French homepage source and `site/home.css` is its stylesheet. Pair reader-facing strings with their English equivalents in `site/home-translations.json`. The build translates text nodes, human-readable attributes and JSON-LD strings. Use relative `docs/fr/` links to generated guides so the English build can select `docs/en/` and resolve assets from `/en/`.

The homepage links to the catalogue, audio processing and MCP guides. Keep the scope of native floating-point DSP, CLI playback policies and strict bit-perfect output distinct. The detailed compatibility and physical validation notes are in the linked guides.

The collage assets live in `assets/fanzine/`. The footer identifies the album artwork and links to the source files and their rights notices. The homepage uses resized WebP copies. The newsprint texture was created with ImageGen. Barlow Condensed and Geist are served locally with their SIL Open Font License notices. The home social card has its own image and localized descriptions.

The bare site URL follows the saved `aede-language` preference or the browser language. The explicit French `index.html` link also works with browser storage disabled. Both homepage versions share section IDs, so switching languages keeps the current section.

Documentation language links open the same guide in the other language. When a matching anchor is available, the link keeps the current section. It opens the top of the translated guide when the section has no matching anchor.

Repository references use the published `main` branch, declared once as `REPOSITORY_BRANCH` in the publisher. The Markdown source link opens GitHub's editor for the page's selected language.

## Navigation behaviour

`guide.js` stores the sidebar's scroll position and expanded groups in session storage before navigation and restores them after layout. It opens the active page's group without resetting the menu to its top, making only the smallest scroll adjustment if the active item would otherwise fall outside the visible menu (on a first visit or after changing language). Ordinary menu links retain the exact saved position. Search matches commands, topics and section names without losing the pre-search expanded-group state. The mobile menu supports keyboard focus and Escape. Fragment navigation opens any enclosing `details` elements before scrolling. Code blocks offer clipboard copying when the browser permits it, with a terminal header for shell examples.

## DSP illustrations

The Markdown DSP introduction illustrates the three local CLI playback policies with authored SVG images under `assets/audio/`. The decoded-FLAC integrity reference shows the MD5 comparison at complete EOF and the original decoded integer PCM used for it. The publisher resolves and copies the source assets for each guide.

`explainers.js` provides synthetic interactive models for the PCM path, normalization/headroom, source intersample peaks, broad shelves, stereo downmix, rate conversion, integer dither, compatible or reset track joins and peak/spectrum observation. Controls update explanatory values and accessible readouts. The illustrations never play audio, access user files or claim to reproduce every internal detail of the Rust engine. They animate only while visible, stop when the document is hidden, and become static under `prefers-reduced-motion` while retaining interactive controls.

## Verification and GitHub Pages

`tools/check-site.py dist-site` validates local files, heading fragments, unique IDs, descriptions, canonical URLs and bilingual `hreflang` counterparts. `build-site.py --check` runs the same validation immediately after publishing. The default checker permits only the core RustDoc entry to be missing before the separate Cargo documentation step.

The Pages workflow generates the site, builds RustDoc without dependencies, copies the Cargo documentation into `dist-site/docs/rust/`, then runs:

```sh
python3 tools/check-site.py dist-site --require-rustdoc
```

Canonical metadata, language alternates, `sitemap.xml`, `robots.txt` and `.nojekyll` are generated with the site. The default base URL is `https://craft-and-code.github.io/aede/`; pass `--base-url` when reviewing another deployment URL. The generated tree is the artifact to publish.

The signup form posts directly to the configured email relay. Visitor addresses are not stored in the public repository or browser storage. Changing a recipient or privacy statement requires updating the authored landing page and the corresponding Markdown information pages together. A local preview and an intercepted browser submission cannot confirm activation or delivery of the external email service; that is verified by its recipient confirmation flow.

FormSubmit activation is a recipient-side setup step. Initially, the form action contains the recipient address; that address remains readable in the public HTML until it is replaced. After the recipient activates the form, use FormSubmit’s “Invisible emails” identifier in the action (`https://formsubmit.co/<identifier>`) instead of the address. This identifier is intended for public form submissions; it is distinct from the private activation link and from an Email Link URL under `/el/`. Never publish the activation link or disguise a plaintext recipient address with client-side encoding. The visitor-facing signup stays a single email field and button. Contact and data requests use the maintainer-provided FormSubmit Email Link.

## Shared architecture diagrams

The bilingual [ecosystem guide](../docs/manual/ecosystem.md) has a compact shared-library overview, three expandable application component diagrams and a complete ecosystem diagram at the end. Each crate belongs to its maintaining project; FlacCompagnon's CLI is `flaccompagnon-cli`, not `aede-cli`. Editable PlantUML sources live in `docs/diagrams/ecosystem/`; checked-in SVG/PNG assets live in `site/assets/architecture/`. Regenerate them locally with an official PlantUML JAR and Java:

```sh
python3 tools/render-ecosystem-diagrams.py --jar /path/to/plantuml.jar
```

Rendering uses Smetana and the SANDBOX security profile; source diagrams are not sent to a remote service. PlantUML is an optional authoring tool, not a website-build/runtime dependency. The normal site workflow publishes the checked-in assets on a push to main, without an Aède version/tag change. Update the shared node/edge definitions and both translations together when the crate architecture changes.

## Link sharing preview

The homepage uses `assets/fanzine/social.png`, a 1200×630 PNG with localized Open Graph and Twitter descriptions. Documentation pages use `assets/og-image-v2.png` and `assets/og-image-v2-en.png`. The documentation cards have editable SVG sources alongside them. Sharing services can retain an already fetched preview until their next rescrape.

## Direct installer links

The Pages workflow reads the latest stable release of this repository and passes
the metadata to the static publisher. The site does not contact the GitHub API
from the visitor's browser. The main button uses the detected desktop platform
when that installer is published. The chevron also works with the keyboard and
keeps GitHub Releases available if the browser or a package cannot be matched.
A release publication queues the usual Pages build from the default branch.

The browser controls are a source snapshot of [FlacCompagnon 8746a7c3](https://github.com/craft-and-code/FlacCompagnon/commit/8746a7c38d25357485507fd4b5c4479ff2f69d99).
The Apple and Linux pictograms come from [Simple Icons](https://github.com/simple-icons/simple-icons/tree/bdb4f106a53f2468024038146b41b590200caa87/icons), a CC0 project.
