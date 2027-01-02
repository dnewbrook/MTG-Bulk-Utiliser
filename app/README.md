# Commander Collection Swap Planner

A Windows-first, local-first desktop app for comparing Commander decks with a
personal card collection. The current phases provide Scryfall card/tag data
sync, ManaBox-style CSV collection import, and pasted decklist import with
local deck review and explainable swap suggestions.

## Development requirements

- Node.js 20.19 or newer.
- Rust stable.
- On Windows: Microsoft C++ Build Tools with **Desktop development with C++**
  and the Microsoft Edge WebView2 Runtime.
- On Linux/WSL for Linux development: Tauri's WebKitGTK and system build
  dependencies from the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/).

The Windows app must be built and smoke-tested with the Windows toolchain.
This checkout is in WSL's Linux filesystem; frontend checks can run here, but
Windows packaging requires a Windows environment. See the project proposal in
`../plans/commander-collection-swap-planner.md`.

## Windows package builds

The GitHub Actions workflow `.github/workflows/windows-build.yml` runs the
frontend tests and builds the Windows MSI and NSIS setup executable on a
Windows runner. It runs on pushes, pull requests, and manual dispatches. To
start a build, push the branch to GitHub or run **Windows build** from the
repository's **Actions** tab. Download the
`commander-collection-swap-planner-windows-x64` artifact from the completed
workflow run; artifacts are retained for 14 days. The installer is not code
signed, so Windows may show a SmartScreen warning.

## Commands

From this directory:

```sh
npm install
npm run dev
npm run test
npm run build
npm run tauri dev
```

`npm run dev` runs only the frontend. Database, Scryfall sync, and collection
import commands require `npm run tauri dev`.

## Local data and Scryfall

The SQLite database is stored in the operating system's Tauri application-data
directory by default. Change the data folder in **Settings**; it contains the
database and a `decks/` folder for deck files. Changing folders copies and
verifies the database before switching, and keeps the original database in
place. Oracle Cards and Oracle Tags are downloaded from Scryfall's current
bulk-data catalog and cached locally. Collection rows are resolved through
Scryfall's documented card-collection endpoint; only card identifiers/names,
set codes, and collector numbers are sent for resolution. The app does not send
collection quantities, purchase prices, condition, or notes.

Use **Export database backup** in the inventory summary to save a consistent
SQLite copy containing the collection, saved decks, and cached card data. The
backup is unencrypted; store it somewhere private. **Restore database backup**
replaces the current database after a confirmation and validates the selected
file first. Before replacing anything, the app automatically saves a safety
backup beside the active database; the resulting path is shown when restore
completes.

The collection importer previews rows before saving. For matching printings,
choose whether to set the imported quantity or add to the existing quantity.
Unmatched and invalid rows remain visible instead of being silently imported.

You can also add a card from the Collection panel without importing a CSV:
search Scryfall by name, choose the printing, set its quantity, condition,
language, and foil status, then add it. This always adds to the selected
printing's existing quantity. Only the search term is sent to Scryfall;
quantity and collection details remain local.

## Deck import

Paste one quantity-prefixed card per line, such as `1 Sol Ring` or
`1x Sol Ring`. Optional printing details may follow as `(SET) 123` or
`[SET] 123`. `Commander`, `Mainboard`, and `Sideboard` headings are recognized;
without a commander section, mark one or two commander cards in the preview.
Malformed lines and unresolved card names stay visible for correction.

Decks are saved locally after card resolution. The review shows section counts,
color identity, off-color mainboard cards, and Commander legality reported by
Scryfall. Direct Moxfield URL fetching is not enabled; paste a decklist export.
Use **Save as text** to export a readable sectioned list or **Save app file** to
preserve card and printing identifiers in the app's JSON format. **Load deck
file** accepts either format, resolves every card before saving a new local deck,
and makes the imported deck active. The selected saved deck is restored when the
app restarts.

## Swap suggestions

Sync Scryfall Oracle Tag data and import a collection before analyzing a saved
deck. Suggestions compare direct tag overlap with a possible cut and tags you
explicitly prioritize. The tool shows deck-copy coverage and Tagger's weight
categories; these are community-maintained functional signals, not a power or
synergy score.

Candidates are filtered by owned copies, commander color identity, Commander
legality, and cards already in the deck (basic lands are handled separately).
Selections reserve available copies and do not alter the saved deck. Copy the
generated decklist preview to use selected swaps elsewhere.
