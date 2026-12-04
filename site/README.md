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

## Landing-page languages

`site/index.html` is the single French landing-page source. `site/home-translations.json` maps exact French strings to their English equivalents. The build translates text nodes, human-readable attributes and JSON-LD strings while preserving the HTML structure. `site/translations.js` uses the generated `home-strings.js` dictionary for dynamic landing-page labels; there is no second handwritten translation list. The generated English home uses localized documentation links and assets relative to its `/en/` path.

The initial **Listen** illustration is Sillons: a pointer-reactive 3D ring surface, with a finite impulse on click, Enter or Space. Arrow keys move the relief; Escape restores its resting shape. The **Explore** graph and **Preserve** copy illustration retain their existing selectors and behaviour. `sillons.js` owns only the Sillons surface, independently of the remaining homepage interactions in `app.js`.

Three.js 0.180.0 is pinned under `vendor/three-0.180.0/`, with its upstream MIT license and provenance. It is loaded only when the illustration is visible, from the site's own origin; visitors do not contact a CDN. A projected Canvas 2D version remains interactive if the module or WebGL is unavailable, including during context loss. Rendering stops when the illustration is hidden, the document is hidden or the gesture has settled. Reduced motion applies changes immediately without spring or impulse animation. This is an illustration, not a visualization of real playback or a microphone input.

Language choices are explicit on documentation pages, point to the same guide in the other language, and save the shared `aede-language` preference. Navigation uses ordinary page links; scripts enhance the page but are not required to read it.

Repository references use the published `main` branch, declared once as `REPOSITORY_BRANCH` in the publisher. The Markdown source link opens GitHub's editor for the page's selected language; unpublished local source changes become available there when pushed to that branch.

## Audio formats and DSP availability

The DSP landing section links to the bilingual `dsp/formats` and `dsp/effects` guides registered in `docs/site-server-dsp.json`. Keep file decoding, CLI policies, native Phémios controls and physical output claims distinct. Implemented shared effects must not be presented as future research; their presence does not settle Premium pricing or update an installed application. The format engineering matrix and native effects design remain the technical references. Keep every new French landing-page string paired with English in `home-translations.json`.

## Compatibility logos

The server section displays supported protocols in `.ae-compatibility-logos`. Add a list item with a locally stored logo and an accessible brand name when another compatibility is implemented. The row wraps automatically; keep the shared logo dimensions and preserve each asset's proportions. These marks identify protocol compatibility, whose supported methods and client validation remain described in the server guide.

Official assets are stored unchanged under `assets/compatibility/`:

- `subsonic.png`: the [Subsonic pictogram](https://www.subsonic.org/pages/inc/img/subsonic_logo.png) used beside the name on the [official website](https://www.subsonic.org/pages/index.jsp), originally 512 × 406 pixels. No asset-specific license was identified on that website.
- `opensubsonic.svg`: the [OpenSubsonic logo](https://github.com/opensubsonic/open-subsonic-api/blob/main/assets/icons/logo.svg), originally 400 × 400 pixels. The upstream repository uses Apache-2.0; its license is retained in `assets/compatibility/LICENSE-OpenSubsonic.txt`.
- `openhome.png`: the unchanged 48 × 48 [OpenHome Player icon](https://github.com/openhome/ohPlayer/blob/master/linux/OpenHome-48x48.png). The upstream [license notice](https://github.com/openhome/ohPlayer/blob/master/License.txt) refers to MIT; `MitLicense.txt` is retained as `assets/compatibility/LICENSE-OpenHome.txt`. This is OpenHome audio, not the unrelated Open Home Foundation.

`slimproto.svg` and `upnp.svg` are Aède-authored protocol pictograms under the repository license, not official brand marks. SlimProto identifies the [Squeezebox wire protocol](https://lyrion.org/reference/slimproto-protocol/), without claiming the complete Lyrion server API. The UPnP pictogram does not reproduce the [certification mark](https://openconnectivity.org/certification/upnp-certification/). The homepage labels the three M4 profiles as initial implementations pending real-device validation; it does not claim certification, complete protocol coverage or measured gapless behavior.

The browser loads the logos from Aède's own site, without contacting those projects.

Google Cast currently has a factual experimental-profile note and trademark attribution, without an official logo or badge. Before adding a badge, validate a real receiver and review Google's [app/badge guidelines](https://developers.google.com/cast/docs/ux_guidelines) and [brand approval requirements](https://partnermarketinghub.withgoogle.com/brands/google-cast/legal-and-trademarks/legal-requirements/). An official Cast badge must remain unchanged, have the required spacing/size/link and attribution, and must not be replaced by the UI Cast button. Do not invent a Google logo or imply certification. The first Rust controller is not the official Sender SDK; SDK/design-checklist compliance cannot be assumed from software protocol tests.

## Navigation behaviour

`guide.js` stores the sidebar's scroll position and expanded groups in session storage before navigation and restores them after layout. It opens the active page's group without resetting the menu to its top, making only the smallest scroll adjustment if the active item would otherwise fall outside the visible menu (on a first visit or after changing language). Ordinary menu links retain the exact saved position. Searching filters command/topic labels without losing the pre-search expanded-group state. The mobile menu supports keyboard focus and Escape. Fragment navigation opens any enclosing `details` elements before scrolling. Code blocks offer clipboard copying when the browser permits it, with a terminal header for shell examples.

## DSP illustrations

The homepage presents the three **local CLI** playback policies with authored, language-independent SVG images under `assets/audio/`. Captions and alt text are translated through the home dictionary. The same images appear in the Markdown DSP introduction and decoded-FLAC integrity reference; the publisher resolves and copies their source assets. The strict card distinguishes implemented software from pending native Linux and digital-return acceptance. The MD5 diagram branches at original decoded integer PCM and compares only at complete EOF; it never claims a DAC-return checksum or a WAV/MP3 FLAC signature.

The small sample-transfer animations enhance static images, stop outside the viewport or when the document is hidden, and disappear with reduced motion. The homepage MD5 diagram switches to a vertical image on small screens so its complete path remains visible. The diagrams use synthetic values, do not play audio and do not control the Rust player.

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

Open Graph and Twitter image metadata use localized 1200×630 PNG cards (`assets/og-image-v2.png` and `assets/og-image-v2-en.png`), with current vector wordmark and site artwork. The editable SVG sources live alongside them. To regenerate after editing, use an SVG renderer such as `rsvg-convert` (an optional authoring tool, not a site build dependency). The publisher writes the same localized image metadata on home and documentation pages; it never captures an App or contacts a remote image service. A new filename avoids reusing the earlier image URL. Sharing services can retain an already fetched page preview until their next rescrape; updating authored files alone does not deploy the site.
