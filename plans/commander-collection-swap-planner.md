# Commander Collection Swap Planner — Proposal

## Summary

Build a private, local-first application that compares a Commander deck with a
player's owned cards and suggests optional one-for-one swaps. It will use
Scryfall's **Oracle Tags** (functional tags such as ramp, removal, and card
draw) as explainable signals for card-role similarity and deck-role gaps.
Suggestions are candidates for the player to review, not automatic deck edits.

The proposed first release supports:

1. Importing a deck from a pasted card list.
2. Importing a deck from a public Moxfield URL, if a supported and permitted
   access path is confirmed.
3. Importing an owned collection from a CSV export and maintaining quantities.
4. Reviewing ranked, explainable swap suggestions in a simple GUI.

## Recommended approach

Use a **local-first desktop application** with a React + TypeScript interface,
Tauri desktop shell, and SQLite for the deck, collection, and cached card/tag
data. This keeps collection data on the user's machine, provides a familiar
GUI, and avoids requiring a hosted service or account system. The first
release targets **Windows**. Keep platform-specific code isolated so other
desktop platforms can be considered later.

Use Scryfall's published bulk data as the primary card/tag data source rather
than making one API request per card. Scryfall publishes Oracle Tags bulk data,
whose taggings join to Oracle card records by `oracle_id`; its documentation
recommends caching and describes API rate limits. Refresh cached data
periodically and handle failed or unavailable refreshes visibly without
discarding the last good local copy.

**Moxfield feasibility is an early gate.** First investigate whether Moxfield
provides a currently supported, permitted way to retrieve a public deck from
its URL. Do not rely on undocumented endpoints or scraping as the default. If
reliable URL import is unavailable, ship text paste/import first and support a
user-exported text file as a fallback; keep the importer behind an adapter so a
supported Moxfield integration can be added later.

## User experience

### Main flow

1. **Add collection** — import a CSV, preview column mapping, validate card
   names and quantities, then show unresolved rows for correction.
2. **Load deck** — paste a text list or enter a Moxfield URL. Normalize the
   input and show parsed cards, quantities, and unresolved names before
   continuing.
3. **Review deck** — show commander, card count, color identity, and a compact
   overview of functional roles inferred from Oracle Tags.
4. **Find swaps** — show each candidate as “consider replacing X with Y,” with
   the owned quantity, shared tags, deck-role gap or match, and any relevant
   legality/color warnings. Allow sorting/filtering and dismissing suggestions.
5. **Export** — copy or download an updated text deck list after the player
   chooses swaps. Never silently change the source deck.

### Suggested screens

- **Collection:** import/update collection, search owned cards, show quantity
  and data freshness.
- **Deck import/editor:** URL or paste input, parse preview, unresolved-card
  resolution, and editable deck list.
- **Suggestions:** current deck role counts, ranked swap pairs, concise reason
  for each ranking, and selection controls.

Keep the initial UI focused on the import → review → suggestions path. Avoid
accounts, social features, deck publishing, and automatic deck optimization in
the MVP.

## Recommendation behavior

The tool should make its reasoning inspectable. A basic first-pass ranker can:

1. Match the deck and collection cards to Scryfall card records and Oracle Tags.
2. Show direct Oracle Tag coverage as counts and proportions of deck copies.
   A card may count toward multiple tags; do not imply that community tags
   define an ideal deck-role distribution.
3. Compare a candidate owned card's functional tags with the tags on a
   proposed cut to reward preserving a role. Let users optionally mark tags
   they want more of or set minimum counts; only those explicit preferences
   count as role gaps.
4. Rank candidate swaps using tag overlap and user-selected role-gap
   contribution; include mana value, color identity, legality, and quantity as
   constraints or transparent tie-breakers rather than hiding them in an
   opaque score. Show the source tagging weight as a category, not an invented
   numeric probability.
5. Exclude cards not owned in available quantity, the commander, and cards
   already present at their allowed quantity. Prevent one owned copy from being
   allocated to multiple selected swaps.

For the MVP, report the reason in plain language (for example, “keeps the ramp
role of the card being replaced” or “adds a tag you marked as a priority”).
Let users adjust or dismiss recommendations. Tag coverage is an approximation,
not a judgment of power, synergy, or whether a card is good in a particular
commander strategy.

## Data and import design

### Core records

- **Card:** Scryfall identifiers (including `oracle_id`), name, color identity,
  mana value, type, Oracle text, and legality fields needed by the UI.
- **Tag:** stable tag ID, type, label/slug, hierarchy, and optional description.
- **Card-tag association:** Oracle ID, tag ID, and tagging weight.
- **Collection entry:** card ID, owned quantity, optional finish/printing and
  user notes if later needed.
- **Deck and deck entry:** deck metadata, commander, card ID/name resolution,
  and quantity.
- **Import record:** source, timestamp, status, and row-level validation issues
  for recoverable collection/deck imports.

Treat card names as display/input values, not stable keys. Use Scryfall IDs for
card identity and stable tag UUIDs for tag identity. Oracle Tags describe card
function; illustration/art tags should not be used for functional matching.

### Text list parsing

Support common lines such as `1 Sol Ring`, `1x Sol Ring`, and quantity-prefixed
card names. Preserve sideboard/section labels where practical, tolerate blank
lines and comments, and show ambiguous/unmatched entries in a correction step.
Do not silently drop unparsed lines. Treat list syntax as quantity followed by
card name, optionally with an `x` (for example, `1 Sol Ring` or
`1x Sol Ring`). Preserve optional set/collector annotations for resolution;
skip blank lines and recognized section headings such as `Commander`,
`Mainboard`, or `Sideboard`. If a commander section is absent, ask the user to
identify the commander rather than guessing.

### Collection import

Start with a documented CSV import and a mapping/preview screen for the
provided ManaBox-style columns: `Name`, `Set code`, `Set name`, `Collector
number`, `Foil`, `Rarity`, `Quantity`, `ManaBox ID`, `Scryfall ID`, `Purchase
price`, `Misprint`, `Altered`, `Signed`, `Condition`, `Language`, `Proxy`,
`Purchase price currency`, and `Added`. Use `Name` and `Quantity` as required
fields; resolve a supplied `Scryfall ID` to the exact printing and its
`oracle_id`, then fall back to set/collector details and name when needed.
Preserve relevant printing/finish/condition fields where useful, but keep the
core owned-card quantity independent of a printing. Preview and validate rows
before applying changes, and report any unresolved or invalid rows. Keep
collection data independent of this export format so additional adapters can
be added later.

For incremental entry, also provide a name search against Scryfall's documented
card search API, let the user choose a specific printing, and add the requested
quantity to the existing collection entry. Search results should be capped;
collection quantities and condition/finish details remain local.

## Technical outline

- **UI:** React + TypeScript; accessible, responsive screens and explicit
  loading/error/empty states.
- **Desktop/runtime:** Tauri shell with a small native boundary for local file
  access, supported external data downloads, and SQLite access.
- **Storage:** SQLite database in the user's application data directory;
  transactional imports and migrations; never overwrite the collection without
  a preview and confirmation.
- **Data sync:** use Scryfall's Oracle Cards and Oracle Tags bulk files for
  functional matching. Resolve collection printing IDs with the documented
  `/cards/collection` endpoint in batches of no more than 75 identifiers,
  respecting its 2-requests-per-second limit and caching resolved records.
  Deduplicate IDs before lookup and preserve unresolved rows for correction.
  Reassess a full card-printing bulk index only if measured collection-import
  latency warrants the larger download.
- **Moxfield integration:** direct public-URL retrieval remains deferred until
  a supported, permitted route is confirmed. Do not depend on undocumented
  endpoints or scraping. Keep pasted text/file import as the working fallback.
- **Testing:** unit tests for parsers, card/tag matching, recommendation
  constraints and scoring; fixture-based tests for import validation; UI-level
  checks for the core import-to-suggestions flow; packaged-app smoke test on
  the agreed operating system(s).

## Delivery plan

### Phase 0 — Resolve decisions and validate data access

- Verify Scryfall bulk file shapes and the required Oracle ID joins against
  representative records.
- Investigate Moxfield-supported URL access and its usage restrictions.
- Define initial tag target/coverage behavior and supported text-list formats.
- **Exit:** a small technical spike can load sample card/tag data and parse
  representative deck and collection exports; URL-import feasibility is
  documented with a fallback.

### Phase 0 findings — 2026-12-29

- **Scryfall bulk data confirmed.** The live `/bulk-data` catalog exposes
  `oracle_cards` and `oracle_tags`, with changing `updated_at` values,
  timestamped `jsonl_download_uri` URLs, and compressed sizes (approximately
  25.6 MB and 6.2 MB respectively at verification). Bulk files are gzip
  compressed JSON Lines, so ingest them as a stream rather than assuming a
  single JSON array. Metadata supplies the current URLs; do not hardcode the
  timestamped download paths.
- **Oracle Tag join confirmed against live records.** Oracle Tag records have
  stable tag IDs, an `oracle` type, and `taggings` containing `oracle_id` and
  categorical `weight`. A sample tagging for Giant Harbinger's
  `oracle_id` matched the corresponding Oracle Cards record, which includes
  card identity, name, color identity, mana value, type, and format legalities.
  Use the Oracle ID for functional joins, and stable tag UUIDs rather than
  labels/slugs as stored tag identity.
- **Printing resolution clarified.** Oracle Cards contains one representative
  record per Oracle ID; it cannot be assumed to contain every printing ID
  supplied by the collection CSV. Scryfall documents `POST /cards/collection`
  for exact card identifiers, up to 75 per request and limited to 2 requests
  per second. The MVP should deduplicate imported Scryfall IDs, resolve them
  in throttled batches, cache the returned `oracle_id`, and report `not_found`
  identifiers for correction.
- **Recommendation semantics set.** Display direct-tag counts and proportions
  without claiming that the current list is deficient against a universal
  ideal. Preserve tag-role overlap when suggesting a cut/addition; let the
  player explicitly prioritize tags or enter minimum counts to drive a
  role-gap boost. Present Tagger weights as their published categories.
- **Text-list spike passed.** Representative quantity-prefixed forms
  (`1 Card Name`, `1x Card Name`, and a line with set/collector annotation)
  parsed as intended; blank lines and section headings are not card entries.
  This was a format check only, not production importer code. Keep unmatched
  lines visible for correction.
- **Collection CSV shape captured.** The user supplied the expected ManaBox
  header names, including `Name`, `Quantity`, `Scryfall ID`, and set/collector
  fields. No actual CSV file or representative data row was available, so
  quoted-field behavior and real-world values still need a fixture during
  implementation.
- **Moxfield URL import not validated.** No official public deck API
  documentation or supported programmatic URL-import route was identified in
  this check; the help pages were not accessible reliably from the research
  environment. Therefore direct URL import is not a Phase 1 dependency.
  Start with text paste/import (including user-provided Moxfield text export
  when available); revisit URL retrieval only if Moxfield documents a
  supported route.
- **Phase 0 outcome:** Scryfall source, data shape, and join are validated;
  import syntax and collection identifier strategy are defined. Proceed with
  text import as the baseline and keep Moxfield URL import a gated follow-up.

### Phase 1 — Data foundation and collection import

- Create the application shell, SQLite schema, and migrations.
- Implement Scryfall bulk-data cache/update flow with validation and clear
  failures.
- Implement CSV collection import, preview, resolution, and quantity updates.
- **Exit:** a user can import, inspect, and retain an owned collection locally.

### Phase 1 implementation — 2026-12-29

- Implemented the React + TypeScript frontend and Tauri desktop shell in
  `app/`, with a local SQLite database and versioned schema migrations.
- Added streaming, transactional ingestion of Scryfall Oracle Cards and
  Oracle Tags, including tag hierarchy and card-tag associations. Refresh
  errors preserve the previously cached data.
- Added ManaBox-style CSV parsing, validation, preview, card-printing
  resolution through Scryfall's collection endpoint, correction of unresolved
  rows, and set-or-add quantity imports. Inventory attributes and quantities
  remain local.
- Validation passed: frontend tests and production build; Rust formatting and
  unit tests; live Scryfall bulk-sync and collection-resolution tests. A
  database-upgrade regression test passes, and launching the Linux Tauri app
  under WSL migrated the existing database to schema version 2.
- **Phase 1 status:** implementation is in place. A full import through the
  desktop UI still needs a representative CSV fixture, and Windows packaging
  has not been tested; this WSL checkout only verifies the Linux development
  target.

### Phase 2 — Deck import and validation

- Implement text parsing, card resolution, commander identification, and
  unresolved-card correction.
- Add a Moxfield URL adapter only if a supported route is confirmed after
  Phase 0; otherwise keep text/file import as the only Moxfield path.
- Display deck contents and basic counts/identity checks.
- **Exit:** the user can load a deck through at least pasted text and review
  parsed contents before analysis.

### Phase 2 implementation — 2026-12-29

- Added a decklist parser for quantity-prefixed lines, Commander/Mainboard/
  Sideboard headings, `*CMDR*` markers, optional set/collector annotations,
  comments, and visible line-specific parse errors.
- Added Scryfall resolution and correction of unmatched names, with resolved
  printing metadata for color identity, mana value, type, and Commander
  legality.
- Added a transactional SQLite migration and local deck persistence. Users can
  select one or two commander cards, review saved deck contents and section
  counts, and see off-color mainboard or non-legal card warnings.
- Validation passed: 6 frontend tests, 9 native Rust tests, live Scryfall card
  resolution, TypeScript production build, and a WSL Tauri launch that
  migrated the app database to schema version 3. A browser-preview parse smoke
  test displayed the expected three card rows and parsed printing annotations.
- **Phase 2 status:** pasted-list import and local review are implemented.
  Moxfield URL fetching remains intentionally unavailable pending a supported
  documented route; Windows packaging and a full native-window import using a
  user-provided decklist remain untested.

### Phase 3 — Explainable recommendations

- Calculate functional-tag coverage and identify candidate cuts/additions.
- Enforce owned quantity, commander protection, duplicate, color identity, and
  relevant legality constraints.
- Present ranked swap pairs with specific explanations and allow selection,
  dismissal, and export.
- **Exit:** suggestions are reproducible, constrained by inventory, and
  explain why each card was suggested.

### Phase 3 implementation — 2026-12-29

- Added local analysis for saved decks using direct Oracle Tag joins. Coverage
  reports tagged copies over commander-plus-mainboard copies; tags may overlap
  and are not compared to a universal ideal.
- Added candidate constraints for remaining owned quantity, commander color
  identity, Scryfall Commander legality, and cards already present in the deck.
  Recommendations are limited to the top three candidates per mainboard line.
  Basic lands may be suggested more than once, bounded by remaining copies.
- Ranked candidates by explicit user-prioritized tags, shared tags with the
  proposed cut, mana-value distance, available quantity, then name. The UI
  shows the contributing Tagger weight categories and plain-language reasons,
  not an invented probability or power score.
- Added UI controls for tag priorities, selecting and dismissing suggestions,
  removing selected swaps, restoring dismissed suggestions, and copying a
  non-destructive updated decklist preview. Selected additions cannot exceed
  available copies; the saved deck is unchanged.
- Validation passed: 9 frontend tests, TypeScript production build, Rust
  formatting, and 10 native tests (2 live-network tests ignored). Recommendation
  constraints and ranking were verified with a database fixture. The Tauri
  development target compiled and launched under WSL.
- **Phase 3 status:** explainable local recommendations and export are
  implemented. A populated native-window end-to-end run and Windows packaging
  remain unverified; Moxfield URL import remains deferred pending a documented,
  supported route.

### Phase 4 — Usability and release

- Improve import error handling, accessibility, empty/loading states, and
  database backup/export.
- Add individual collection entry: search Scryfall by card name, select a
  printing, and add its quantity without replacing copies already owned.
- Test install/update behavior and package for the selected platforms.
- Add further collection formats or advanced preference controls based on
  actual user feedback.
- **Exit:** documented installation and a tested end-to-end workflow for the
  agreed platforms.

### Phase 4 implementation increment — Individual collection entry (2026-12-30)

- Added a collection-panel name search using Scryfall card search, with up to
  20 recent printing results per query. Returned printing records are cached
  locally so a selected result can be added to the existing collection workflow.
- Added quantity, condition, language, and foil fields. Saving always uses
  additive quantity mode, so adding a new copy cannot replace copies already
  recorded for that printing and finish/condition/language combination.
- Only the card-name search is sent to Scryfall; collection quantity and
  condition/finish details remain local. No database migration was needed.
- Validation passed: 9 frontend tests, TypeScript production build, Rust
  formatting, and 11 native tests (3 live-network tests ignored by default).
  The new search-and-cache integration test passed against Scryfall's live
  search endpoint, and the updated Tauri app compiled and launched under WSL.
- **Increment status:** individual card search/add is implemented; the
  remaining Phase 4 usability and release work is still planned.

### Phase 4 implementation increment — Database backup export (2026-12-30)

- Added a native save dialog and SQLite online-backup snapshot for exporting
  the complete local database, including collection, saved decks, and cached
  Scryfall data. Export does not modify the active database.
- Prevented selecting the active database itself as the backup destination.
  The resulting SQLite file is unencrypted, and the UI and README say so.
- Added a focused backup test that verifies schema and local data are copied.
  A guard test also confirms that the active database cannot be selected as
  its own backup destination, and a file-backed test reopens the exported
  SQLite backup. Frontend tests/build, Rust formatting, 14 native tests (3
  live-network tests ignored), and a native Tauri development launch pass.
- **Increment status:** backup export is implemented; broader
  accessibility/empty-state review and install/package testing remain planned.

### Phase 4 implementation increment — Configurable storage and deck files (2026-12-30)

- Added Settings for choosing the local data folder. The database and a
  `decks/` folder share that location; changing folders copies and verifies
  the current SQLite database before switching and leaves the original intact.
- Persisted the active saved deck across app restarts.
- Added readable text and app-native JSON deck save/load. Loading validates the
  deck, resolves all card printings before creating a new saved deck, and makes
  that deck active. The native format preserves card and printing identifiers.
- Added native folder/file pickers and documented the storage and deck-file
  workflow in the app README.
- Validation passed: 13 frontend tests, TypeScript production build, Rust
  formatting, 16 native tests (3 live-network tests ignored), and a Tauri
  development startup smoke test. WSL emitted graphics-device warnings, but
  the Vite frontend and native application both started.
- Deck-file export remains a copy-on-save workflow; database backups are still
  unencrypted.

### Phase 4 implementation increment — Database backup restore (2026-12-31)

- Added restore from a selected SQLite backup. The app rejects invalid or
  unsupported schema versions and refuses to restore the active database over
  itself.
- Restore replaces the collection, saved decks, and cached card/tag data only
  after confirmation. Before applying the restore, the app writes a verified
  safety backup beside the active database; failed restores attempt to recover
  the original database from that safety copy.
- Validation passed: 13 frontend tests, TypeScript production build, Rust
  formatting, 18 native tests (3 live-network tests ignored). Focused native
  tests cover successful replacement, safety-copy contents, unsupported
  backups, and refusing to restore the active database.

### Phase 4 implementation increment — Windows packaging workflow (2027-01-01)

- Added a GitHub Actions workflow that runs frontend tests and builds the MSI
  and NSIS Windows installers on a Windows x64 runner for pushes, pull requests,
  and manual dispatches.
- Installer artifacts are uploaded for 14 days. The first remote workflow run
  and installation smoke test remain pending; installers are not code signed.

## Risks and mitigations

| Risk | Mitigation |
| --- | --- |
| Moxfield URL retrieval is restricted or changes | Validate first; isolate integration; provide text/file fallback. |
| Community tags are incomplete, change over time, or include incorrect associations | Show tag-based reasoning and freshness; allow dismissals; avoid presenting scores as objective truth. |
| Card name collisions or alternate printings complicate matching | Resolve to Scryfall IDs; use set/collector details when supplied; require review for ambiguous rows. |
| Deck recommendations miss strategy-specific context | Keep the user in control; expose contributing tags and constraints; support manual exclusions/preferences later. |
| Large bulk downloads or stale data create poor UX | Cache data, show last refresh and errors, validate downloads, and preserve the last good dataset. |
| Local inventory loss | Provide explicit database backup/export, verified restore, and a pre-restore safety copy. |

## Decisions confirmed

- Target Windows for the first release; keep the design open to other desktop
  platforms later.
- Store deck and collection data locally; no cloud sync or accounts in the
  initial scope.
- Import the provided ManaBox-style CSV format, including its Scryfall ID,
  set/collector, finish, and quantity fields.
- Treat direct public Moxfield URL import as desirable, not a blocker; use
  pasted/imported text if a supported URL route is unavailable.
- Balance filling functional-role gaps with matching the card being replaced.
- Include Commander legality, color identity, and owned-quantity checks.

## Reference notes

- [Scryfall API overview](https://scryfall.com/docs/api) — request headers,
  usage guidance, and use of card data.
- [Scryfall Tags API documentation](https://scryfall.com/docs/api/tags) —
  Oracle Tags, stable tag IDs, taggings, and the Oracle ID join.
- [Scryfall API rate limits](https://scryfall.com/docs/api/rate-limits) —
  caching and request-rate guidance.
- [Scryfall collection endpoint](https://scryfall.com/docs/api/cards/collection)
  — exact card identifier lookup and batch/rate limits.
- [Scryfall bulk data catalog](https://api.scryfall.com/bulk-data) — current
  download metadata and update timestamps.
- [Scryfall Tagger](https://tagger.scryfall.com/) — community-maintained tag
  source.
