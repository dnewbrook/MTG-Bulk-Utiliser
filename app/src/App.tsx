import { useEffect, useMemo, useRef, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import "./App.css";

import {
  type CollectionCsvResult,
  type CollectionDraftRow,
  parseCollectionCsv,
} from "./lib/collection-import";
import {
  type DeckDraftRow,
  type DeckParseResult,
  type DeckResolvedCard,
  parseDecklist,
} from "./lib/deck-import";

interface AppStatus {
  oracleCardCount: number;
  oracleTagCount: number;
  collectionEntryCount: number;
  collectionCopyCount: number;
  lastCardDataUpdate: string | null;
  lastTagDataUpdate: string | null;
}

interface CollectionItem {
  scryfallId: string;
  oracleId: string;
  name: string;
  setCode: string;
  collectorNumber: string;
  quantity: number;
  foil: boolean;
  condition: string;
  language: string;
  proxy: boolean;
  altered: boolean;
  signed: boolean;
  misprint: boolean;
}

interface ResolvedCard {
  rowId: string;
  scryfallId: string;
  oracleId: string;
  name: string;
  setCode: string;
  collectorNumber: string;
}

interface ResolveResponse {
  matches: ResolvedCard[];
  notFoundRowIds: string[];
}

interface ImportSummary {
  importedEntries: number;
  importedCopies: number;
  mode: string;
}

interface SavedDeckEntry extends Omit<DeckResolvedCard, "rowId"> {
  entryOrder: number;
  section: "commander" | "mainboard" | "sideboard";
  quantity: number;
}

interface SavedDeck {
  deckId: number;
  name: string;
  entries: SavedDeckEntry[];
}

interface DeckResolveResponse {
  matches: DeckResolvedCard[];
  notFoundRowIds: string[];
}

function messageFromError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function formatIdentity(identity: string[]): string {
  const colors = ["W", "U", "B", "R", "G"].filter((color) =>
    identity.includes(color),
  );
  return colors.length > 0 ? colors.join("") : "Colorless";
}

function formatUpdatedAt(value: string | null): string {
  if (!value) {
    return "Not downloaded yet";
  }
  const timestamp = value.split(": ").slice(1).join(": ");
  const parsed = new Date(timestamp);
  return Number.isNaN(parsed.getTime()) ? timestamp : parsed.toLocaleString();
}

function mapImportRow(row: CollectionDraftRow) {
  if (!row.resolvedCard) {
    throw new Error(`CSV row ${row.rowId} has not been resolved.`);
  }
  return {
    scryfallId: row.resolvedCard.scryfallId,
    oracleId: row.resolvedCard.oracleId,
    name: row.resolvedCard.name,
    setCode: row.resolvedCard.setCode || row.setCode,
    collectorNumber: row.resolvedCard.collectorNumber || row.collectorNumber,
    quantity: row.quantity,
    foil: row.foil,
    condition: row.condition,
    language: row.language,
    proxy: row.proxy,
    altered: row.altered,
    signed: row.signed,
    misprint: row.misprint,
    purchasePrice: row.purchasePrice || null,
    purchasePriceCurrency: row.purchasePriceCurrency || null,
    added: row.added || null,
  };
}

function App() {
  const fileInput = useRef<HTMLInputElement>(null);
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [collection, setCollection] = useState<CollectionItem[]>([]);
  const [decks, setDecks] = useState<SavedDeck[]>([]);
  const [deckRows, setDeckRows] = useState<DeckDraftRow[]>([]);
  const [deckText, setDeckText] = useState("");
  const [deckName, setDeckName] = useState("New Commander Deck");
  const [deckErrors, setDeckErrors] = useState<string[]>([]);
  const [selectedDeckId, setSelectedDeckId] = useState<number | null>(null);
  const [rows, setRows] = useState<CollectionDraftRow[]>([]);
  const [fileErrors, setFileErrors] = useState<string[]>([]);
  const [fileName, setFileName] = useState("");
  const [quantityMode, setQuantityMode] = useState<"set" | "add">("set");
  const [isLoading, setIsLoading] = useState(true);
  const [activeTask, setActiveTask] = useState<
    "sync" | "resolve" | "import" | "deck-resolve" | "deck-save" | null
  >(null);
  const [runtimeAvailable] = useState(isTauri());
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  const validRows = useMemo(
    () => rows.filter((row) => row.errors.length === 0),
    [rows],
  );
  const resolvedRows = useMemo(
    () => validRows.filter((row) => row.resolvedCard !== undefined),
    [validRows],
  );
  const unresolvedCount = validRows.length - resolvedRows.length;
  const validDeckRows = useMemo(
    () => deckRows.filter((row) => row.errors.length === 0),
    [deckRows],
  );
  const resolvedDeckRows = useMemo(
    () =>
      validDeckRows.filter((row) => row.resolvedCard !== undefined),
    [validDeckRows],
  );
  const unresolvedDeckCount = validDeckRows.length - resolvedDeckRows.length;
  const selectedDeck = decks.find((deck) => deck.deckId === selectedDeckId);
  const selectedDeckSummary = useMemo(() => {
    if (!selectedDeck) {
      return null;
    }
    const commanders = selectedDeck.entries.filter(
      (entry) => entry.section === "commander",
    );
    const commanderIdentity = new Set(
      commanders.flatMap((entry) => entry.colorIdentity),
    );
    const mainboard = selectedDeck.entries.filter(
      (entry) => entry.section === "mainboard",
    );
    const sideboardCount = selectedDeck.entries
      .filter((entry) => entry.section === "sideboard")
      .reduce((count, entry) => count + entry.quantity, 0);
    const mainboardCount = mainboard.reduce(
      (count, entry) => count + entry.quantity,
      0,
    );
    const offColorCards = mainboard.filter((entry) =>
      entry.colorIdentity.some((color) => !commanderIdentity.has(color)),
    );
    const notCommanderLegal = selectedDeck.entries.filter(
      (entry) =>
        entry.commanderLegality &&
        entry.commanderLegality !== "legal" &&
        entry.section !== "sideboard",
    );
    return {
      commanderIdentity: formatIdentity([...commanderIdentity]),
      commanderCount: commanders.length,
      mainboardCount,
      sideboardCount,
      offColorCards,
      notCommanderLegal,
    };
  }, [selectedDeck]);

  async function refreshData() {
    const [nextStatus, nextCollection, nextDecks] = await Promise.all([
      invoke<AppStatus>("get_app_status"),
      invoke<CollectionItem[]>("get_collection"),
      invoke<SavedDeck[]>("get_decks"),
    ]);
    setStatus(nextStatus);
    setCollection(nextCollection);
    setDecks(nextDecks);
    setSelectedDeckId((current) =>
      current && nextDecks.some((deck) => deck.deckId === current)
        ? current
        : (nextDecks[0]?.deckId ?? null),
    );
  }

  useEffect(() => {
    if (!runtimeAvailable) {
      setIsLoading(false);
      return;
    }
    refreshData()
      .catch((cause: unknown) => {
        setError(`Could not load the local app database: ${messageFromError(cause)}`);
      })
      .finally(() => setIsLoading(false));
  }, [runtimeAvailable]);

  async function handleSync() {
    setActiveTask("sync");
    setError("");
    setNotice("");
    try {
      const result = await invoke<{
        oracleCards: number;
        oracleTags: number;
        cardTaggings: number;
        updatedAt: string;
        alreadyCurrent: boolean;
      }>("sync_scryfall");
      await refreshData();
      setNotice(
        result.alreadyCurrent
          ? "Scryfall card and tag data are already current."
          : `Updated ${result.oracleCards.toLocaleString()} cards and ${result.oracleTags.toLocaleString()} tags (${result.cardTaggings.toLocaleString()} card-tag links).`,
      );
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setActiveTask(null);
    }
  }

  async function handleFileChange(file?: File) {
    setError("");
    setNotice("");
    setRows([]);
    setFileErrors([]);
    setFileName("");
    if (!file) {
      return;
    }
    try {
      const parsed: CollectionCsvResult = parseCollectionCsv(await file.text());
      setFileName(file.name);
      setRows(parsed.rows);
      setFileErrors(parsed.fileErrors);
    } catch (cause) {
      setError(`Could not read the selected CSV: ${messageFromError(cause)}`);
    }
  }

  function updateDraft(rowId: string, patch: Partial<CollectionDraftRow>) {
    setRows((current) =>
      current.map((row) =>
        row.rowId === rowId
          ? { ...row, ...patch, resolutionError: undefined, resolvedCard: undefined }
          : row,
      ),
    );
  }

  async function handleResolve() {
    const candidates = validRows;
    if (candidates.length === 0) {
      setError("There are no valid rows to resolve.");
      return;
    }
    setActiveTask("resolve");
    setError("");
    setNotice("");
    try {
      const result = await invoke<ResolveResponse>("resolve_collection_cards", {
        rows: candidates.map((row) => ({
          rowId: row.rowId,
          scryfallId: row.scryfallId || null,
          name: row.name,
          setCode: row.setCode || null,
          collectorNumber: row.collectorNumber || null,
        })),
      });
      const matches = new Map(
        result.matches.map((card) => [card.rowId, card]),
      );
      const notFound = new Set(result.notFoundRowIds);
      setRows((current) =>
        current.map((row) => {
          const resolvedCard = matches.get(row.rowId);
          if (resolvedCard) {
            return { ...row, resolvedCard, resolutionError: undefined };
          }
          if (notFound.has(row.rowId)) {
            return {
              ...row,
              resolvedCard: undefined,
              resolutionError: "No Scryfall match. Check the name/set and retry.",
            };
          }
          return row;
        }),
      );
      setNotice(
        `${result.matches.length} row${result.matches.length === 1 ? "" : "s"} matched; ${result.notFoundRowIds.length} need correction.`,
      );
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setActiveTask(null);
    }
  }

  async function handleImport() {
    if (resolvedRows.length === 0) {
      setError("Resolve at least one valid row before importing.");
      return;
    }
    const skipped = rows.length - resolvedRows.length;
    const operation =
      quantityMode === "add" ? "add these quantities to" : "set matching quantities in";
    const confirmation = `Import ${resolvedRows.length} resolved rows (${resolvedRows.reduce((total, row) => total + row.quantity, 0).toLocaleString()} copies) and ${operation} your collection?${skipped > 0 ? ` ${skipped} unresolved or invalid rows will be skipped.` : ""}`;
    if (!window.confirm(confirmation)) {
      return;
    }

    setActiveTask("import");
    setError("");
    setNotice("");
    try {
      const result = await invoke<ImportSummary>("import_collection_rows", {
        rows: resolvedRows.map(mapImportRow),
        mode: quantityMode,
      });
      await refreshData();
      setNotice(
        `Imported ${result.importedEntries} entries (${result.importedCopies.toLocaleString()} copies).`,
      );
      setRows([]);
      setFileErrors([]);
      setFileName("");
      if (fileInput.current) {
        fileInput.current.value = "";
      }
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setActiveTask(null);
    }
  }

  function clearDraft() {
    setRows([]);
    setFileErrors([]);
    setFileName("");
    setError("");
    setNotice("");
    if (fileInput.current) {
      fileInput.current.value = "";
    }
  }

  function handleParseDeck() {
    const parsed: DeckParseResult = parseDecklist(deckText);
    setDeckRows(parsed.rows);
    setDeckErrors(parsed.errors);
    setError("");
    setNotice(
      parsed.rows.length > 0
        ? `Parsed ${parsed.rows.length} card lines. Review sections, then resolve names.`
        : "",
    );
  }

  function updateDeckDraft(rowId: string, patch: Partial<DeckDraftRow>) {
    setDeckRows((current) =>
      current.map((row) => {
        if (row.rowId !== rowId) {
          return row;
        }
        const cardChanged =
          ("name" in patch && patch.name !== row.name) ||
          ("setCode" in patch && patch.setCode !== row.setCode) ||
          ("collectorNumber" in patch &&
            patch.collectorNumber !== row.collectorNumber);
        return {
          ...row,
          ...patch,
          ...(cardChanged
            ? { resolutionError: undefined, resolvedCard: undefined }
            : {}),
        };
      }),
    );
  }

  async function handleResolveDeck() {
    if (validDeckRows.length === 0) {
      setError("There are no valid card lines to resolve.");
      return;
    }
    setActiveTask("deck-resolve");
    setError("");
    setNotice("");
    try {
      const result = await invoke<DeckResolveResponse>(
        "resolve_collection_cards",
        {
          rows: validDeckRows.map((row) => ({
            rowId: row.rowId,
            scryfallId: null,
            name: row.name,
            setCode: row.setCode || null,
            collectorNumber: row.collectorNumber || null,
          })),
        },
      );
      const matches = new Map(
        result.matches.map((card) => [card.rowId, card]),
      );
      const notFound = new Set(result.notFoundRowIds);
      setDeckRows((current) =>
        current.map((row) => {
          const resolvedCard = matches.get(row.rowId);
          if (resolvedCard) {
            return { ...row, resolvedCard, resolutionError: undefined };
          }
          if (notFound.has(row.rowId)) {
            return {
              ...row,
              resolvedCard: undefined,
              resolutionError: "No Scryfall match. Check the name/set and retry.",
            };
          }
          return row;
        }),
      );
      setNotice(
        `${result.matches.length} card line${result.matches.length === 1 ? "" : "s"} matched; ${result.notFoundRowIds.length} need correction.`,
      );
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setActiveTask(null);
    }
  }

  async function handleSaveDeck() {
    if (
      deckRows.length === 0 ||
      deckRows.length !== resolvedDeckRows.length
    ) {
      setError("Resolve every card line and correct parse errors before saving.");
      return;
    }
    const commanders = resolvedDeckRows.filter(
      (row) => row.section === "commander",
    );
    if (commanders.length === 0 || commanders.length > 2) {
      setError("Mark one or two resolved cards as commander.");
      return;
    }
    if (commanders.some((row) => row.quantity !== 1)) {
      setError("Each commander must have a quantity of one.");
      return;
    }
    if (!deckName.trim()) {
      setError("Enter a name for this deck.");
      return;
    }
    const copyCount = resolvedDeckRows.reduce(
      (total, row) => total + row.quantity,
      0,
    );
    if (
      !window.confirm(
        `Save "${deckName.trim()}" with ${commanders.length} commander${commanders.length === 1 ? "" : "s"} and ${copyCount.toLocaleString()} total cards?`,
      )
    ) {
      return;
    }

    setActiveTask("deck-save");
    setError("");
    setNotice("");
    try {
      const entries = resolvedDeckRows.map((row) => {
        const card = row.resolvedCard;
        if (!card) {
          throw new Error(`Deck line ${row.lineNumber} is not resolved.`);
        }
        return {
          scryfallId: card.scryfallId,
          section: row.section,
          quantity: row.quantity,
        };
      });
      const deckId = await invoke<number>("save_deck", {
        input: {
          name: deckName,
          entries,
        },
      });
      await refreshData();
      setSelectedDeckId(deckId);
      setDeckRows([]);
      setDeckText("");
      setDeckErrors([]);
      setDeckName("New Commander Deck");
      setNotice("Deck saved locally.");
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setActiveTask(null);
    }
  }

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <div className="brand-mark" aria-hidden="true">M</div>
          <div>
            <p className="eyebrow">COMMANDER TOOLKIT</p>
            <h1>Collection planner</h1>
          </div>
        </div>
        <div className="topbar-note">
          <span className="local-indicator" />
          Stored on this device
        </div>
      </header>

      <main className="page-content">
        <section className="intro">
          <div>
            <p className="eyebrow">PHASE 2 · DECK IMPORT</p>
            <h2>Bring a deck into view.</h2>
            <p className="intro-copy">
              Paste a Commander list, review card identity and color checks,
              then compare it with your local collection.
            </p>
          </div>
          <div className="phase-pill"><span>02</span> Deck import</div>
        </section>

        {error && <div className="alert alert-error" role="alert">{error}</div>}
        {notice && <div className="alert alert-success" role="status">{notice}</div>}
        {!runtimeAvailable && (
          <div className="alert alert-info" role="status">
            Web preview only. Run <code>npm run tauri dev</code> to enable the
            local database, Scryfall sync, and collection saving.
          </div>
        )}

        <section className="overview-grid" aria-label="Local data overview">
          <article className="panel data-panel">
            <div className="panel-heading">
              <div>
                <p className="eyebrow">CARD DATA</p>
                <h3>Scryfall catalog</h3>
              </div>
              <span className={`status-dot ${status?.oracleCardCount ? "is-ready" : ""}`} />
            </div>
            <p className="metric">
              {isLoading ? "…" : (status?.oracleCardCount ?? 0).toLocaleString()}
              <span> Oracle cards</span>
            </p>
            <div className="data-detail">
              <span>{(status?.oracleTagCount ?? 0).toLocaleString()} Oracle Tags</span>
              <span>Updated {formatUpdatedAt(status?.lastCardDataUpdate ?? null)}</span>
            </div>
            <button
              className="button button-secondary"
              onClick={handleSync}
              disabled={!runtimeAvailable || activeTask !== null}
              type="button"
            >
              {activeTask === "sync" ? "Updating catalog…" : status?.oracleCardCount ? "Check for updates" : "Download card data"}
            </button>
            <p className="helper-text">
              Downloads Scryfall’s Oracle Cards and functional Oracle Tags,
              then caches them locally.
            </p>
          </article>

          <article className="panel collection-summary">
            <div className="panel-heading">
              <div>
                <p className="eyebrow">YOUR INVENTORY</p>
                <h3>Owned cards</h3>
              </div>
              <span className="summary-icon" aria-hidden="true">▤</span>
            </div>
            <p className="metric">
              {isLoading ? "…" : (status?.collectionCopyCount ?? 0).toLocaleString()}
              <span> copies</span>
            </p>
            <div className="data-detail">
              <span>{(status?.collectionEntryCount ?? 0).toLocaleString()} printings</span>
              <span>Local database</span>
            </div>
            <a className="text-link" href="#collection-list">
              View collection <span aria-hidden="true">↓</span>
            </a>
            <p className="helper-text">
              Your collection stays on this device. Only card names,
              identifiers, and optional printing details are sent for
              resolution; quantities and collection notes stay local.
            </p>
          </article>
        </section>

        <section className="panel deck-import-panel" aria-labelledby="deck-import-title">
          <div className="section-heading">
            <div className="section-number">1</div>
            <div>
              <p className="eyebrow">DECK IMPORT</p>
              <h3 id="deck-import-title">Paste a Commander decklist</h3>
            </div>
          </div>
          <p className="section-copy">
            Paste quantity-prefixed card lines. Moxfield URL fetching is not
            enabled; paste a decklist export instead.
          </p>
          <label className="field-label" htmlFor="deck-name">Deck name</label>
          <input
            id="deck-name"
            className="deck-name-input"
            value={deckName}
            onChange={(event) => setDeckName(event.currentTarget.value)}
          />
          <label className="field-label" htmlFor="deck-list">Decklist</label>
          <textarea
            id="deck-list"
            className="deck-textarea"
            value={deckText}
            onChange={(event) => {
              setDeckText(event.currentTarget.value);
              setDeckRows([]);
              setDeckErrors([]);
              setError("");
              setNotice("");
            }}
            placeholder={"Commander\n1 Muldrotha, the Gravetide\nMainboard\n1 Sol Ring\n1 Arcane Signet (CMM) 378"}
            rows={8}
            spellCheck={false}
          />
          <p className="helper-text deck-import-note">
            Accepts <code>1 Sol Ring</code>, <code>1x Sol Ring</code>, and
            optional <code>(SET) 123</code> or <code>[SET] 123</code> printing
            details. Use section headings to identify commanders; otherwise
            mark one or two commander cards in the preview.
          </p>
          <div className="deck-import-actions">
            <button
              className="button button-primary"
              onClick={handleParseDeck}
              disabled={!deckText.trim() || activeTask !== null}
              type="button"
            >
              Parse list
            </button>
            {(deckRows.length > 0 || deckErrors.length > 0) && (
              <button
                className="button button-quiet"
                onClick={() => {
                  setDeckText("");
                  setDeckRows([]);
                  setDeckErrors([]);
                  setError("");
                  setNotice("");
                }}
                disabled={activeTask !== null}
                type="button"
              >
                Clear
              </button>
            )}
          </div>

          {deckErrors.length > 0 && (
            <div className="validation-errors" role="alert">
              <strong>Decklist needs attention</strong>
              <ul>{deckErrors.map((item) => <li key={item}>{item}</li>)}</ul>
            </div>
          )}

          {deckRows.length > 0 && (
            <>
              <div className="preview-heading">
                <div>
                  <h4>Deck preview</h4>
                  <p>
                    {deckRows.length} lines · {resolvedDeckRows.length} matched
                    {" · "}{unresolvedDeckCount} awaiting resolution
                  </p>
                </div>
                <button
                  className="button button-secondary"
                  onClick={() => void handleResolveDeck()}
                  disabled={
                    !runtimeAvailable ||
                    activeTask !== null ||
                    validDeckRows.length === 0
                  }
                  type="button"
                >
                  {activeTask === "deck-resolve" ? "Resolving cards…" : "Resolve cards"}
                </button>
              </div>
              <div className="table-scroll">
                <table className="data-table deck-preview-table">
                  <thead>
                    <tr>
                      <th>Line</th>
                      <th>Card</th>
                      <th>Set</th>
                      <th>Collector #</th>
                      <th>Qty</th>
                      <th>Section</th>
                      <th>Result</th>
                    </tr>
                  </thead>
                  <tbody>
                    {deckRows.map((row) => (
                      <tr key={row.rowId}>
                        <td className="muted-cell">{row.lineNumber}</td>
                        <td>
                          {row.resolutionError ? (
                            <input
                              aria-label={`Card name on line ${row.lineNumber}`}
                              className="table-input"
                              value={row.name}
                              onChange={(event) =>
                                updateDeckDraft(row.rowId, {
                                  name: event.currentTarget.value,
                                })
                              }
                            />
                          ) : (
                            <span className="card-name">
                              {row.resolvedCard?.name ?? row.name}
                            </span>
                          )}
                          {row.errors.map((item) => (
                            <small className="row-error" key={item}>{item}</small>
                          ))}
                          {row.resolutionError && (
                            <small className="row-error">{row.resolutionError}</small>
                          )}
                        </td>
                        <td>
                          {row.resolutionError ? (
                            <input
                              aria-label={`Set code on line ${row.lineNumber}`}
                              className="table-input short-input"
                              value={row.setCode}
                              onChange={(event) =>
                                updateDeckDraft(row.rowId, {
                                  setCode: event.currentTarget.value,
                                })
                              }
                            />
                          ) : (
                            row.resolvedCard?.setCode ?? row.setCode ?? "—"
                          )}
                        </td>
                        <td>
                          {row.resolutionError ? (
                            <input
                              aria-label={`Collector number on line ${row.lineNumber}`}
                              className="table-input short-input"
                              value={row.collectorNumber}
                              onChange={(event) =>
                                updateDeckDraft(row.rowId, {
                                  collectorNumber: event.currentTarget.value,
                                })
                              }
                            />
                          ) : (
                            row.resolvedCard?.collectorNumber ??
                            row.collectorNumber ??
                            "—"
                          )}
                        </td>
                        <td>
                          <input
                            aria-label={`Quantity on line ${row.lineNumber}`}
                            className="table-input quantity-input"
                            type="number"
                            min="1"
                            step="1"
                            value={row.quantity || ""}
                            onChange={(event) =>
                              updateDeckDraft(row.rowId, {
                                quantity: Number(event.currentTarget.value),
                              })
                            }
                          />
                        </td>
                        <td>
                          <select
                            aria-label={`Section for line ${row.lineNumber}`}
                            className="section-select"
                            value={row.section}
                            onChange={(event) => {
                              const section = event.currentTarget.value;
                              if (
                                section === "commander" ||
                                section === "mainboard" ||
                                section === "sideboard"
                              ) {
                                updateDeckDraft(row.rowId, { section });
                              }
                            }}
                          >
                            <option value="commander">Commander</option>
                            <option value="mainboard">Mainboard</option>
                            <option value="sideboard">Sideboard</option>
                          </select>
                        </td>
                        <td>
                          {row.errors.length > 0 ? (
                            <span className="badge badge-error">Invalid line</span>
                          ) : row.resolvedCard ? (
                            <span className="badge badge-success">Matched</span>
                          ) : row.resolutionError ? (
                            <span className="badge badge-warning">Review</span>
                          ) : (
                            <span className="badge">Ready to resolve</span>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              <div className="deck-import-actions deck-save-actions">
                <button
                  className="button button-primary"
                  onClick={() => void handleSaveDeck()}
                  disabled={
                    !runtimeAvailable ||
                    activeTask !== null ||
                    deckRows.length === 0 ||
                    deckRows.length !== resolvedDeckRows.length
                  }
                  type="button"
                >
                  {activeTask === "deck-save" ? "Saving deck…" : "Save deck locally"}
                </button>
              </div>
            </>
          )}
        </section>

        <section className="panel deck-review-panel" aria-labelledby="deck-review-title">
          <div className="section-heading">
            <div className="section-number">2</div>
            <div>
              <p className="eyebrow">LOCAL DECKS</p>
              <h3 id="deck-review-title">Deck review</h3>
            </div>
          </div>
          {decks.length === 0 ? (
            <div className="empty-state">
              <h4>No saved decks yet</h4>
              <p>Resolve and save a decklist to review its contents here.</p>
            </div>
          ) : (
            <>
              <div className="deck-picker" aria-label="Saved decks">
                {decks.map((deck) => (
                  <button
                    key={deck.deckId}
                    className={`deck-picker-button ${deck.deckId === selectedDeckId ? "is-selected" : ""}`}
                    onClick={() => setSelectedDeckId(deck.deckId)}
                    type="button"
                  >
                    {deck.name}
                  </button>
                ))}
              </div>
              {selectedDeck && selectedDeckSummary && (
                <>
                  <div className="deck-summary">
                    <div>
                      <span className="eyebrow">COMMANDERS</span>
                      <strong>{selectedDeckSummary.commanderCount}</strong>
                    </div>
                    <div>
                      <span className="eyebrow">MAINBOARD</span>
                      <strong>{selectedDeckSummary.mainboardCount}</strong>
                    </div>
                    <div>
                      <span className="eyebrow">SIDEBOARD</span>
                      <strong>{selectedDeckSummary.sideboardCount}</strong>
                    </div>
                    <div>
                      <span className="eyebrow">COMMANDER IDENTITY</span>
                      <strong>{selectedDeckSummary.commanderIdentity}</strong>
                    </div>
                  </div>
                  {selectedDeckSummary.offColorCards.length > 0 && (
                    <div className="deck-check deck-check-warning" role="status">
                      Outside commander color identity:{" "}
                      {selectedDeckSummary.offColorCards
                        .map((entry) => entry.name)
                        .join(", ")}.
                    </div>
                  )}
                  {selectedDeckSummary.notCommanderLegal.length > 0 && (
                    <div className="deck-check deck-check-warning" role="status">
                      Not Commander-legal:{" "}
                      {selectedDeckSummary.notCommanderLegal
                        .map((entry) => `${entry.name} (${entry.commanderLegality})`)
                        .join(", ")}.
                    </div>
                  )}
                  {selectedDeckSummary.offColorCards.length === 0 &&
                    selectedDeckSummary.notCommanderLegal.length === 0 && (
                      <div className="deck-check deck-check-ok" role="status">
                        No color-identity or Commander legality issues found.
                      </div>
                    )}
                  <div className="table-scroll">
                    <table className="data-table deck-review-table">
                      <thead>
                        <tr>
                          <th>Card</th>
                          <th>Section</th>
                          <th>Identity</th>
                          <th>Mana value</th>
                          <th>Commander legality</th>
                          <th className="number-cell">Qty</th>
                        </tr>
                      </thead>
                      <tbody>
                        {selectedDeck.entries.map((entry) => (
                          <tr key={`${entry.entryOrder}-${entry.scryfallId}`}>
                            <td>
                              <span className="card-name">{entry.name}</span>
                              <small className="sub-cell">
                                {entry.setCode.toUpperCase()} {entry.collectorNumber}
                              </small>
                            </td>
                            <td>{entry.section}</td>
                            <td>{formatIdentity(entry.colorIdentity)}</td>
                            <td>{entry.manaValue ?? "—"}</td>
                            <td>{entry.commanderLegality ?? "Unknown"}</td>
                            <td className="number-cell quantity-value">{entry.quantity}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                </>
              )}
            </>
          )}
        </section>

        <section className="panel import-panel" aria-labelledby="import-title">
          <div className="section-heading">
            <div className="section-number">3</div>
            <div>
              <p className="eyebrow">COLLECTION IMPORT</p>
              <h3 id="import-title">Bring in your ManaBox CSV</h3>
            </div>
          </div>
          <p className="section-copy">
            Preview first, resolve cards against Scryfall, then confirm the
            quantities to save locally.
          </p>

          <div className="file-picker">
            <input
              ref={fileInput}
              id="collection-file"
              type="file"
              accept=".csv,text/csv"
              onChange={(event) => void handleFileChange(event.currentTarget.files?.[0])}
            />
            <label htmlFor="collection-file" className="button button-primary">
              Choose CSV file
            </label>
            <span className="file-name">{fileName || "No file selected"}</span>
            {rows.length > 0 && (
              <button className="button button-quiet" onClick={clearDraft} type="button">
                Clear
              </button>
            )}
          </div>

          <p className="helper-text import-note">
            Required columns: <code>Name</code> and <code>Quantity</code>.
            Scryfall ID is preferred; set code and collector number can also
            identify a printing.
          </p>

          {fileErrors.length > 0 && (
            <div className="validation-errors" role="alert">
              <strong>CSV needs attention</strong>
              <ul>{fileErrors.map((item, index) => <li key={`${index}-${item}`}>{item}</li>)}</ul>
            </div>
          )}

          {rows.length > 0 && (
            <>
              <div className="preview-heading">
                <div>
                  <h4>Import preview</h4>
                  <p>{rows.length} rows · {resolvedRows.length} matched · {unresolvedCount} awaiting resolution</p>
                </div>
                <button
                  className="button button-secondary"
                  onClick={() => void handleResolve()}
                  disabled={!runtimeAvailable || activeTask !== null || validRows.length === 0}
                  type="button"
                >
                  {activeTask === "resolve" ? "Resolving cards…" : "Resolve cards"}
                </button>
              </div>

              <div className="table-scroll">
                <table className="data-table preview-table">
                  <thead>
                    <tr>
                      <th>CSV row</th>
                      <th>Card</th>
                      <th>Scryfall ID</th>
                      <th>Set</th>
                      <th>Collector #</th>
                      <th>Qty</th>
                      <th>Result</th>
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((row) => (
                      <tr key={row.rowId}>
                        <td className="muted-cell">{row.rowId}</td>
                        <td>
                          {row.resolutionError ? (
                            <input
                              aria-label={`Card name for CSV row ${row.rowId}`}
                              className="table-input"
                              value={row.name}
                              onChange={(event) => updateDraft(row.rowId, { name: event.currentTarget.value })}
                            />
                          ) : (
                            <span className="card-name">{row.resolvedCard?.name ?? row.name}</span>
                          )}
                          {row.errors.map((item) => <small className="row-error" key={item}>{item}</small>)}
                          {row.resolutionError && <small className="row-error">{row.resolutionError}</small>}
                        </td>
                        <td>
                          {row.resolutionError ? (
                            <input
                              aria-label={`Scryfall ID for CSV row ${row.rowId}`}
                              className="table-input"
                              value={row.scryfallId}
                              onChange={(event) => updateDraft(row.rowId, { scryfallId: event.currentTarget.value })}
                            />
                          ) : (
                            row.resolvedCard?.scryfallId ?? row.scryfallId ?? "—"
                          )}
                        </td>
                        <td>
                          {row.resolutionError ? (
                            <input
                              aria-label={`Set code for CSV row ${row.rowId}`}
                              className="table-input short-input"
                              value={row.setCode}
                              onChange={(event) => updateDraft(row.rowId, { setCode: event.currentTarget.value })}
                            />
                          ) : (
                            row.resolvedCard?.setCode ?? row.setCode ?? "—"
                          )}
                        </td>
                        <td>
                          {row.resolutionError ? (
                            <input
                              aria-label={`Collector number for CSV row ${row.rowId}`}
                              className="table-input short-input"
                              value={row.collectorNumber}
                              onChange={(event) => updateDraft(row.rowId, { collectorNumber: event.currentTarget.value })}
                            />
                          ) : (
                            row.resolvedCard?.collectorNumber ?? row.collectorNumber ?? "—"
                          )}
                        </td>
                        <td>{row.quantity || "—"}</td>
                        <td>
                          {row.errors.length > 0 ? (
                            <span className="badge badge-error">Invalid</span>
                          ) : row.resolvedCard ? (
                            <span className="badge badge-success">Matched</span>
                          ) : row.resolutionError ? (
                            <span className="badge badge-warning">Review</span>
                          ) : (
                            <span className="badge">Ready to resolve</span>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>

              <div className="import-footer">
                <fieldset className="quantity-mode">
                  <legend>When a printing is already in your collection</legend>
                  <label>
                    <input
                      type="radio"
                      name="quantity-mode"
                      checked={quantityMode === "set"}
                      onChange={() => setQuantityMode("set")}
                    />
                    Set imported quantity
                  </label>
                  <label>
                    <input
                      type="radio"
                      name="quantity-mode"
                      checked={quantityMode === "add"}
                      onChange={() => setQuantityMode("add")}
                    />
                    Add to existing quantity
                  </label>
                </fieldset>
                <button
                  className="button button-primary"
                  onClick={() => void handleImport()}
                  disabled={!runtimeAvailable || activeTask !== null || resolvedRows.length === 0}
                  type="button"
                >
                  {activeTask === "import" ? "Saving collection…" : `Import ${resolvedRows.length} matched rows`}
                </button>
              </div>
            </>
          )}
        </section>

        <section className="panel collection-panel" id="collection-list">
          <div className="section-heading">
            <div className="section-number">4</div>
            <div>
              <p className="eyebrow">LOCAL INVENTORY</p>
              <h3>Collection</h3>
            </div>
          </div>
          {collection.length === 0 ? (
            <div className="empty-state">
              <div className="empty-icon" aria-hidden="true">✦</div>
              <h4>Your collection will appear here</h4>
              <p>Import a CSV above to see owned cards and quantities.</p>
            </div>
          ) : (
            <div className="table-scroll">
              <table className="data-table">
                <thead>
                  <tr>
                    <th>Card</th>
                    <th>Set</th>
                    <th>Collector #</th>
                    <th>Finish</th>
                    <th>Condition</th>
                    <th className="number-cell">Qty</th>
                  </tr>
                </thead>
                <tbody>
                  {collection.map((item) => (
                    <tr key={`${item.scryfallId}-${item.foil}-${item.condition}-${item.language}`}>
                      <td><span className="card-name">{item.name}</span>{item.language !== "English" && <small className="sub-cell">{item.language}</small>}</td>
                      <td>{item.setCode.toUpperCase()}</td>
                      <td>{item.collectorNumber}</td>
                      <td>{item.foil ? "Foil" : "Regular"}</td>
                      <td>{item.condition}</td>
                      <td className="number-cell quantity-value">{item.quantity}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </section>

        <footer className="page-footer">
          <span>Commander Collection Swap Planner</span>
          <span>Phase 2 · Deck import and review</span>
        </footer>
      </main>
    </div>
  );
}

export default App;
