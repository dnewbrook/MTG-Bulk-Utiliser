import { useEffect, useMemo, useRef, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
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
import {
  deckFileStem,
  formatDecklist,
  parseNativeDeck,
  serializeNativeDeck,
} from "./lib/deck-files";
import {
  buildUpdatedDecklist,
  canSelectSwap,
  recommendationKey,
  type RecommendationData,
  type SavedDeck,
  type SwapRecommendation,
} from "./lib/recommendations";

interface AppStatus {
  oracleCardCount: number;
  oracleTagCount: number;
  collectionEntryCount: number;
  collectionCopyCount: number;
  lastCardDataUpdate: string | null;
  lastTagDataUpdate: string | null;
}

interface AppSettings {
  dataFolder: string;
  databasePath: string;
  decksFolder: string;
  lastActiveDeckId: number | null;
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

interface CollectionSearchResult {
  scryfallId: string;
  oracleId: string;
  name: string;
  setCode: string;
  collectorNumber: string;
}

interface ImportSummary {
  importedEntries: number;
  importedCopies: number;
  mode: string;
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

function recommendationReason(recommendation: SwapRecommendation): string {
  const reasons: string[] = [];
  if (recommendation.sharedTags.length > 0) {
    reasons.push(
      `Keeps ${recommendation.sharedTags
        .map((tag) => `${tag.label} (${tag.weight})`)
        .join(", ")} role`,
    );
  }
  if (recommendation.priorityTags.length > 0) {
    reasons.push(
      `matches priority tag${recommendation.priorityTags.length === 1 ? "" : "s"}: ${recommendation.priorityTags
        .map((tag) => tag.label)
        .join(", ")}`,
    );
  }
  return `${reasons.join("; ")}.`;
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
  const settingsDialog = useRef<HTMLDialogElement>(null);
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [appSettings, setAppSettings] = useState<AppSettings | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [collection, setCollection] = useState<CollectionItem[]>([]);
  const [collectionSearchTerm, setCollectionSearchTerm] = useState("");
  const [collectionSearchResults, setCollectionSearchResults] = useState<
    CollectionSearchResult[]
  >([]);
  const [selectedCollectionCard, setSelectedCollectionCard] =
    useState<CollectionSearchResult | null>(null);
  const [collectionSearchAttempted, setCollectionSearchAttempted] =
    useState(false);
  const [singleAddQuantity, setSingleAddQuantity] = useState("1");
  const [singleAddFoil, setSingleAddFoil] = useState(false);
  const [singleAddCondition, setSingleAddCondition] = useState("Near Mint");
  const [singleAddLanguage, setSingleAddLanguage] = useState("English");
  const [decks, setDecks] = useState<SavedDeck[]>([]);
  const [deckRows, setDeckRows] = useState<DeckDraftRow[]>([]);
  const [deckText, setDeckText] = useState("");
  const [deckName, setDeckName] = useState("New Commander Deck");
  const [deckErrors, setDeckErrors] = useState<string[]>([]);
  const [selectedDeckId, setSelectedDeckId] = useState<number | null>(null);
  const [analysis, setAnalysis] = useState<RecommendationData | null>(null);
  const [analysisLoading, setAnalysisLoading] = useState(false);
  const [analysisError, setAnalysisError] = useState("");
  const [priorityTagIds, setPriorityTagIds] = useState<string[]>([]);
  const [selectedSwaps, setSelectedSwaps] = useState<SwapRecommendation[]>([]);
  const [dismissedRecommendationKeys, setDismissedRecommendationKeys] =
    useState<string[]>([]);
  const [rows, setRows] = useState<CollectionDraftRow[]>([]);
  const [fileErrors, setFileErrors] = useState<string[]>([]);
  const [fileName, setFileName] = useState("");
  const [quantityMode, setQuantityMode] = useState<"set" | "add">("set");
  const [isLoading, setIsLoading] = useState(true);
  const [activeTask, setActiveTask] = useState<
    | "sync"
    | "resolve"
    | "import"
    | "deck-resolve"
    | "deck-save"
    | "collection-search"
    | "collection-add"
    | "backup"
    | "restore"
    | "data-folder"
    | "deck-file-load"
    | "deck-file-save"
    | null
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
  const visibleRecommendations = useMemo(
    () =>
      (analysis?.recommendations ?? []).filter(
        (recommendation) =>
          !dismissedRecommendationKeys.includes(
            recommendationKey(recommendation),
          ),
      ),
    [analysis, dismissedRecommendationKeys],
  );
  const updatedDecklist = useMemo(() => {
    if (!selectedDeck || selectedSwaps.length === 0) {
      return "";
    }
    return buildUpdatedDecklist(selectedDeck.entries, selectedSwaps);
  }, [selectedDeck, selectedSwaps]);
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

  async function refreshData(resetDeckSelection = false): Promise<SavedDeck[]> {
    const [nextStatus, nextCollection, nextDecks, nextSettings] = await Promise.all([
      invoke<AppStatus>("get_app_status"),
      invoke<CollectionItem[]>("get_collection"),
      invoke<SavedDeck[]>("get_decks"),
      invoke<AppSettings>("get_app_settings"),
    ]);
    setStatus(nextStatus);
    setCollection(nextCollection);
    setDecks(nextDecks);
    setAppSettings(nextSettings);
    setSelectedDeckId((current) =>
      !resetDeckSelection &&
      current &&
      nextDecks.some((deck) => deck.deckId === current)
        ? current
        : !resetDeckSelection &&
            nextSettings.lastActiveDeckId &&
            nextDecks.some(
              (deck) => deck.deckId === nextSettings.lastActiveDeckId,
            )
          ? nextSettings.lastActiveDeckId
          : (nextDecks[0]?.deckId ?? null),
    );
    return nextDecks;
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

  useEffect(() => {
    const dialog = settingsDialog.current;
    if (!dialog) {
      return;
    }
    if (settingsOpen && !dialog.open) {
      dialog.showModal();
    } else if (!settingsOpen && dialog.open) {
      dialog.close();
    }
  }, [settingsOpen]);

  useEffect(() => {
    if (!runtimeAvailable || selectedDeckId === null) {
      setAnalysis(null);
      setAnalysisLoading(false);
      setAnalysisError("");
      return;
    }

    let active = true;
    setAnalysis(null);
    setAnalysisLoading(true);
    setAnalysisError("");
    invoke<RecommendationData>("get_deck_recommendations", {
      deckId: selectedDeckId,
      priorityTagIds,
    })
      .then((result) => {
        if (active) {
          setAnalysis(result);
        }
      })
      .catch((cause: unknown) => {
        if (active) {
          setAnalysisError(messageFromError(cause));
        }
      })
      .finally(() => {
        if (active) {
          setAnalysisLoading(false);
        }
      });

    return () => {
      active = false;
    };
  }, [
    priorityTagIds,
    runtimeAvailable,
    selectedDeckId,
    status?.collectionCopyCount,
    status?.lastTagDataUpdate,
    status?.oracleTagCount,
  ]);

  useEffect(() => {
    setSelectedSwaps([]);
    setDismissedRecommendationKeys([]);
  }, [
    collection,
    selectedDeckId,
    status?.lastTagDataUpdate,
    status?.oracleTagCount,
  ]);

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

  async function handleDatabaseRestore() {
    setError("");
    setNotice("");
    try {
      const selected = await open({
        title: "Choose database backup to restore",
        directory: false,
        multiple: false,
        filters: [
          {
            name: "SQLite database backup",
            extensions: ["sqlite3", "db", "sqlite"],
          },
        ],
      });
      const backupPath = Array.isArray(selected) ? selected[0] : selected;
      if (!backupPath) {
        return;
      }
      const backupName = backupPath.split(/[\\/]/).pop() || "selected backup";
      if (
        !window.confirm(
          `Restore "${backupName}"? This replaces the current collection, saved decks, and cached card data. The app will first save an automatic safety backup.`,
        )
      ) {
        return;
      }

      setActiveTask("restore");
      const safetyBackupPath = await invoke<string>("restore_database_backup", {
        backupPath,
      });
      try {
        const restoredDecks = await refreshData(true);
        const activeDeckId = restoredDecks[0]?.deckId ?? null;
        setSelectedDeckId(activeDeckId);
        await persistActiveDeck(activeDeckId);
        setSelectedSwaps([]);
        setDismissedRecommendationKeys([]);
        setAnalysis(null);
      } catch (cause) {
        setError(
          `Database restore completed, but refreshing the app failed: ${messageFromError(cause)}. The pre-restore safety backup is at ${safetyBackupPath}.`,
        );
        return;
      }
      setNotice(
        `Database restored. Pre-restore safety backup saved at ${safetyBackupPath}.`,
      );
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setActiveTask(null);
    }
  }

  async function handleDatabaseBackup() {
    setActiveTask("backup");
    setError("");
    setNotice("");
    try {
      const destinationPath = await save({
        title: "Export local database backup",
        defaultPath: "commander-collection-backup.sqlite3",
        filters: [
          {
            name: "SQLite database",
            extensions: ["sqlite3", "db"],
          },
        ],
      });
      if (!destinationPath) {
        return;
      }
      await invoke("export_database_backup", { destinationPath });
      const fileName = destinationPath.split(/[\\/]/).pop() || "backup file";
      setNotice(`Database backup saved as ${fileName}.`);
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setActiveTask(null);
    }
  }

  async function handleChangeDataFolder() {
    if (!appSettings) {
      return;
    }
    setError("");
    setNotice("");
    try {
      const selected = await open({
        title: "Choose app data folder",
        directory: true,
        multiple: false,
        defaultPath: appSettings.dataFolder,
      });
      const selectedFolder = Array.isArray(selected) ? selected[0] : selected;
      if (!selectedFolder || selectedFolder === appSettings.dataFolder) {
        return;
      }
      if (
        !window.confirm(
          `Copy the current database to "${selectedFolder}"? The original database will be kept in its current folder.`,
        )
      ) {
        return;
      }

      setActiveTask("data-folder");
      const updatedSettings = await invoke<AppSettings>("change_data_folder", {
        dataFolder: selectedFolder,
      });
      setAppSettings(updatedSettings);
      await refreshData();
      setSettingsOpen(false);
      setNotice("App data folder changed. The original database was kept.");
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setActiveTask(null);
    }
  }

  async function handleSaveDeckFile(format: "txt" | "json") {
    if (!selectedDeck || !appSettings) {
      return;
    }
    setActiveTask("deck-file-save");
    setError("");
    setNotice("");
    try {
      const extension = format === "json" ? "json" : "txt";
      const path = await save({
        title: "Save deck file",
        defaultPath: `${appSettings.decksFolder}/${deckFileStem(selectedDeck.name)}.${extension}`,
        filters: [
          {
            name: format === "json" ? "Commander planner deck" : "Text decklist",
            extensions: [extension],
          },
        ],
      });
      if (!path) {
        return;
      }
      const contents =
        format === "json"
          ? serializeNativeDeck(selectedDeck)
          : formatDecklist(selectedDeck);
      await invoke("write_deck_file", { path, contents });
      setNotice(`Deck saved to ${path.split(/[\\/]/).pop() || "file"}.`);
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setActiveTask(null);
    }
  }

  async function handleLoadDeckFile() {
    if (!appSettings) {
      return;
    }
    setActiveTask("deck-file-load");
    setError("");
    setNotice("");
    try {
      const selected = await open({
        title: "Load deck file",
        directory: false,
        multiple: false,
        defaultPath: appSettings.decksFolder,
        filters: [
          {
            name: "Commander deck files",
            extensions: ["txt", "json"],
          },
        ],
      });
      const path = Array.isArray(selected) ? selected[0] : selected;
      if (!path) {
        return;
      }

      const contents = await invoke<string>("read_deck_file", { path });
      const isNative = path.toLowerCase().endsWith(".json");
      const fileStem =
        path.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, "").trim() ||
        "Imported deck";
      const sourceRows = isNative
        ? parseNativeDeck(contents).entries.map((entry, index) => ({
            rowId: String(index + 1),
            name: entry.name,
            quantity: entry.quantity,
            section: entry.section,
            setCode: entry.setCode,
            collectorNumber: entry.collectorNumber,
            scryfallId: entry.scryfallId,
          }))
        : (() => {
            const parsed = parseDecklist(contents);
            if (parsed.errors.length > 0) {
              throw new Error(parsed.errors.join(" "));
            }
            const invalidRows = parsed.rows.filter(
              (row) => row.errors.length > 0,
            );
            if (invalidRows.length > 0) {
              throw new Error(
                invalidRows
                  .map((row) => `Line ${row.lineNumber}: ${row.errors.join(" ")}`)
                  .join(" "),
              );
            }
            return parsed.rows.map((row) => ({
              rowId: row.rowId,
              name: row.name,
              quantity: row.quantity,
              section: row.section,
              setCode: row.setCode,
              collectorNumber: row.collectorNumber,
              scryfallId: null,
            }));
          })();

      const commanders = sourceRows.filter(
        (row) => row.section === "commander",
      );
      if (
        commanders.length === 0 ||
        commanders.length > 2 ||
        commanders.some((row) => row.quantity !== 1)
      ) {
        throw new Error(
          "A saved Commander deck must contain one or two commander cards, each with quantity one.",
        );
      }

      const resolution = await invoke<DeckResolveResponse>(
        "resolve_collection_cards",
        {
          rows: sourceRows.map((row) => ({
            rowId: row.rowId,
            scryfallId: row.scryfallId,
            name: row.name,
            setCode: row.setCode || null,
            collectorNumber: row.collectorNumber || null,
          })),
        },
      );
      const matches = new Map(
        resolution.matches.map((card) => [card.rowId, card]),
      );
      const unresolved = sourceRows.filter((row) => !matches.has(row.rowId));
      if (unresolved.length > 0) {
        throw new Error(
          `Could not resolve every card in the deck file: ${unresolved.map((row) => row.name).join(", ")}.`,
        );
      }

      const deckId = await invoke<number>("save_deck", {
        input: {
          name: isNative ? parseNativeDeck(contents).name : fileStem,
          entries: sourceRows.map((row) => {
            const match = matches.get(row.rowId);
            if (!match) {
              throw new Error(`Could not resolve ${row.name}.`);
            }
            return {
              scryfallId: match.scryfallId,
              section: row.section,
              quantity: row.quantity,
            };
          }),
        },
      });
      await refreshData();
      setSelectedDeckId(deckId);
      await persistActiveDeck(deckId);
      setSelectedSwaps([]);
      setNotice("Deck file imported and saved as a new active deck.");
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

  async function handleCollectionSearch() {
    const searchTerm = collectionSearchTerm.trim();
    if (searchTerm.length < 2) {
      setError("Enter at least two characters to search for a card.");
      return;
    }
    setActiveTask("collection-search");
    setError("");
    setNotice("");
    setCollectionSearchResults([]);
    setSelectedCollectionCard(null);
    setCollectionSearchAttempted(false);
    try {
      const results = await invoke<CollectionSearchResult[]>(
        "search_collection_cards",
        { searchTerm },
      );
      setCollectionSearchResults(results);
      setCollectionSearchAttempted(true);
      if (results.length > 0) {
        setNotice(
          `Found ${results.length} printing${results.length === 1 ? "" : "s"}. Select the one you own.`,
        );
      }
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setActiveTask(null);
    }
  }

  async function handleSingleCardAdd() {
    if (!selectedCollectionCard) {
      setError("Search for and select a card printing before adding it.");
      return;
    }
    const quantity = Number(singleAddQuantity);
    if (!Number.isSafeInteger(quantity) || quantity <= 0) {
      setError("Quantity must be a positive whole number.");
      return;
    }
    setActiveTask("collection-add");
    setError("");
    setNotice("");
    try {
      const result = await invoke<ImportSummary>("import_collection_rows", {
        rows: [
          {
            scryfallId: selectedCollectionCard.scryfallId,
            oracleId: selectedCollectionCard.oracleId,
            name: selectedCollectionCard.name,
            setCode: selectedCollectionCard.setCode,
            collectorNumber: selectedCollectionCard.collectorNumber,
            quantity,
            foil: singleAddFoil,
            condition: singleAddCondition,
            language: singleAddLanguage,
            proxy: false,
            altered: false,
            signed: false,
            misprint: false,
            purchasePrice: null,
            purchasePriceCurrency: null,
            added: null,
          },
        ],
        mode: "add",
      });
      await refreshData();
      setSingleAddQuantity("1");
      setNotice(
        `Added ${result.importedCopies.toLocaleString()} ${singleAddFoil ? "foil " : ""}cop${result.importedCopies === 1 ? "y" : "ies"} of ${selectedCollectionCard.name} to your collection.`,
      );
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

  async function persistActiveDeck(deckId: number | null) {
    await invoke("set_active_deck", { deckId });
    setAppSettings((current) =>
      current ? { ...current, lastActiveDeckId: deckId } : current,
    );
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
      setSelectedSwaps([]);
      setDismissedRecommendationKeys([]);
      await refreshData();
      setSelectedDeckId(deckId);
      await persistActiveDeck(deckId);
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

  function toggleSwap(recommendation: SwapRecommendation) {
    const key = recommendationKey(recommendation);
    setSelectedSwaps((current) => {
      if (current.some((item) => recommendationKey(item) === key)) {
        return current.filter((item) => recommendationKey(item) !== key);
      }
      if (!canSelectSwap(recommendation, current)) {
        return current;
      }
      return [...current, recommendation];
    });
  }

  function dismissRecommendation(recommendation: SwapRecommendation) {
    const key = recommendationKey(recommendation);
    setDismissedRecommendationKeys((current) =>
      current.includes(key) ? current : [...current, key],
    );
    setSelectedSwaps((current) =>
      current.filter((item) => recommendationKey(item) !== key),
    );
  }

  function selectDeck(deckId: number) {
    setSelectedSwaps([]);
    setDismissedRecommendationKeys([]);
    if (deckId !== selectedDeckId) {
      setAnalysis(null);
    }
    setSelectedDeckId(deckId);
    void persistActiveDeck(deckId).catch((cause: unknown) => {
      setError(messageFromError(cause));
    });
  }

  async function copyUpdatedDecklist() {
    if (!selectedDeck || selectedSwaps.length === 0) {
      setError("Select at least one swap before exporting.");
      return;
    }
    if (!navigator.clipboard?.writeText) {
      setError("Clipboard access is unavailable; copy the generated list below.");
      return;
    }
    setError("");
    setNotice("");
    try {
      await navigator.clipboard.writeText(updatedDecklist);
      setNotice("Updated decklist copied. Your saved deck was not changed.");
    } catch (cause) {
      setError(`Could not copy the updated decklist: ${messageFromError(cause)}`);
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
          <button
            className="button button-secondary settings-trigger"
            onClick={() => setSettingsOpen(true)}
            disabled={!runtimeAvailable || activeTask !== null}
            type="button"
          >
            Settings
          </button>
        </div>
      </header>

      <main className="page-content">
        <section className="intro">
          <div>
            <p className="eyebrow">PHASE 3 · SWAP SUGGESTIONS</p>
            <h2>Find swaps you can explain.</h2>
            <p className="intro-copy">
              Compare saved decks with cards you own using Scryfall functional
              tags, commander rules, and the roles you prioritize.
            </p>
          </div>
          <div className="phase-pill"><span>03</span> Swap analysis</div>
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
            <button
              className="button button-secondary backup-button"
              onClick={() => void handleDatabaseBackup()}
              disabled={!runtimeAvailable || activeTask !== null}
              type="button"
            >
              {activeTask === "backup" ? "Saving backup…" : "Export database backup"}
            </button>
            <button
              className="button button-secondary backup-button"
              onClick={() => void handleDatabaseRestore()}
              disabled={!runtimeAvailable || activeTask !== null}
              type="button"
            >
              {activeTask === "restore"
                ? "Restoring database…"
                : "Restore database backup"}
            </button>
            <p className="helper-text">
              Your collection stays on this device. Only card names,
              identifiers, and optional printing details are sent for
              resolution; quantities and collection notes stay local. The
              backup contains your decks, collection, and cached card data. It
              is an unencrypted SQLite file; save it somewhere private.
              Restoring replaces this data after creating a safety backup.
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
          <div className="deck-file-actions">
            <button
              className="button button-secondary"
              onClick={() => void handleLoadDeckFile()}
              disabled={!runtimeAvailable || activeTask !== null}
              type="button"
            >
              {activeTask === "deck-file-load" ? "Loading deck…" : "Load deck file"}
            </button>
            <button
              className="button button-secondary"
              onClick={() => void handleSaveDeckFile("txt")}
              disabled={!runtimeAvailable || !selectedDeck || activeTask !== null}
              type="button"
            >
              Save as text
            </button>
            <button
              className="button button-secondary"
              onClick={() => void handleSaveDeckFile("json")}
              disabled={!runtimeAvailable || !selectedDeck || activeTask !== null}
              type="button"
            >
              Save app file
            </button>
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
                    onClick={() => selectDeck(deck.deckId)}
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

        <section
          className="panel recommendation-panel"
          aria-labelledby="recommendations-title"
        >
          <div className="section-heading">
            <div className="section-number">3</div>
            <div>
              <p className="eyebrow">EXPLAINABLE SWAPS</p>
              <h3 id="recommendations-title">Owned-card suggestions</h3>
            </div>
          </div>
          <p className="section-copy">
            Suggestions preserve tagged roles or match tags you prioritize.
            Review and select swaps yourself; the saved deck is never edited.
          </p>
          {!selectedDeck ? (
            <div className="empty-state">
              <h4>Save a deck to find swaps</h4>
              <p>Recommendations use your saved deck and local collection.</p>
            </div>
          ) : analysisLoading && !analysis ? (
            <div className="empty-state">
              <h4>Analyzing the deck</h4>
              <p>Comparing functional tags with cards in your collection.</p>
            </div>
          ) : analysisError ? (
            <div className="alert alert-error" role="alert">{analysisError}</div>
          ) : analysis && analysis.functionalTags.length === 0 ? (
            <div className="alert alert-info" role="status">
              Download Scryfall card and Oracle Tag data before requesting
              functional-role suggestions.
            </div>
          ) : analysis ? (
            <>
              <div className="priority-selector">
                <label className="field-label" htmlFor="priority-tags">
                  Tags to prioritize
                </label>
                <select
                  id="priority-tags"
                  className="tag-select"
                  multiple
                  size={5}
                  value={priorityTagIds}
                  onChange={(event) =>
                    setPriorityTagIds(
                      Array.from(
                        event.currentTarget.selectedOptions,
                        (option) => option.value,
                      ),
                    )
                  }
                >
                  {analysis.functionalTags.map((tag) => (
                    <option key={tag.tagId} value={tag.tagId}>
                      {tag.label} ({tag.cardCount} tagged cards)
                    </option>
                  ))}
                </select>
                <p className="helper-text">
                  Use Ctrl/Command to select more than one tag. Only the tags
                  you choose count as priority roles.
                </p>
              </div>

              <div className="coverage-panel">
                <div className="preview-heading">
                  <div>
                    <h4>Current tag coverage</h4>
                    <p>
                      Direct Oracle Tag matches across {analysis.totalDeckCopies}
                      {" "}commander and mainboard copies. Tags overlap.
                    </p>
                  </div>
                </div>
                {analysis.tagCoverage.length === 0 ? (
                  <p className="empty-copy">No Oracle Tags are linked to this deck yet.</p>
                ) : (
                  <div className="coverage-grid">
                    {analysis.tagCoverage.slice(0, 12).map((tag) => {
                      const percentage =
                        tag.totalDeckCopies > 0
                          ? Math.round(
                              (tag.taggedCopies / tag.totalDeckCopies) * 100,
                            )
                          : 0;
                      return (
                        <div className="coverage-row" key={tag.tagId}>
                          <span>{tag.label}</span>
                          <strong>
                            {tag.taggedCopies}/{tag.totalDeckCopies} · {percentage}%
                          </strong>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>

              {analysisLoading && (
                <p className="helper-text" role="status">Updating suggestions…</p>
              )}
              {analysis.recommendations.length === 0 ? (
                <div className="empty-state">
                  <h4>No matching owned cards found</h4>
                  <p>
                    Try prioritizing a tag, or check that your collection and
                    Scryfall tag data are available.
                  </p>
                </div>
              ) : visibleRecommendations.length === 0 ? (
                <div className="empty-state">
                  <h4>All suggestions dismissed</h4>
                  <button
                    className="button button-secondary"
                    onClick={() => setDismissedRecommendationKeys([])}
                    type="button"
                  >
                    Restore suggestions
                  </button>
                </div>
              ) : (
                <div className="recommendation-list">
                  {visibleRecommendations.map((recommendation) => {
                    const key = recommendationKey(recommendation);
                    const isSelected = selectedSwaps.some(
                      (item) => recommendationKey(item) === key,
                    );
                    const isSelectable =
                      isSelected ||
                      canSelectSwap(recommendation, selectedSwaps);
                    return (
                      <article className="recommendation-card" key={key}>
                        <label className="recommendation-select">
                          <input
                            type="checkbox"
                            checked={isSelected}
                            disabled={!isSelectable}
                            onChange={() => toggleSwap(recommendation)}
                          />
                          <span className="recommendation-pair">
                            <strong>{recommendation.cutName}</strong>
                            <span aria-hidden="true">→</span>
                            <strong>{recommendation.addName}</strong>
                          </span>
                        </label>
                        <p className="recommendation-reason">
                          {recommendationReason(recommendation)}
                        </p>
                        <p className="recommendation-details">
                          {recommendation.availableCopies.toLocaleString()}
                          {" "}owned copies available
                          {recommendation.cutManaValue !== null &&
                            recommendation.addManaValue !== null &&
                            ` · mana value ${recommendation.cutManaValue} → ${recommendation.addManaValue}`}
                          {recommendation.basicLand &&
                            " · basic lands may be selected more than once"}
                        </p>
                        <div className="recommendation-tags">
                          {recommendation.sharedTags.map((tag) => (
                            <span className="tag-chip" key={`shared-${tag.tagId}`}>
                              Shared: {tag.label} · {tag.weight}
                            </span>
                          ))}
                          {recommendation.priorityTags
                            .filter(
                              (tag) =>
                                !recommendation.sharedTags.some(
                                  (shared) => shared.tagId === tag.tagId,
                                ),
                            )
                            .map((tag) => (
                              <span
                                className="tag-chip tag-chip-priority"
                                key={`priority-${tag.tagId}`}
                              >
                                Priority: {tag.label} · {tag.weight}
                              </span>
                            ))}
                        </div>
                        <button
                          className="button button-quiet dismiss-button"
                          onClick={() => dismissRecommendation(recommendation)}
                          type="button"
                        >
                          Dismiss
                        </button>
                      </article>
                    );
                  })}
                </div>
              )}

              {selectedSwaps.length > 0 && (
                <div className="selected-swaps">
                  <div className="preview-heading">
                    <div>
                      <h4>Selected swaps ({selectedSwaps.length})</h4>
                      <p>Export a copy to review; your saved deck remains unchanged.</p>
                    </div>
                    <button
                      className="button button-primary"
                      onClick={() => void copyUpdatedDecklist()}
                      type="button"
                    >
                      Copy updated decklist
                    </button>
                  </div>
                  <ul>
                    {selectedSwaps.map((swap) => (
                      <li key={recommendationKey(swap)}>
                        {swap.cutName} → {swap.addName}
                        <button
                          className="button button-quiet selected-swap-remove"
                          onClick={() => toggleSwap(swap)}
                          type="button"
                        >
                          Remove
                        </button>
                      </li>
                    ))}
                  </ul>
                  <label className="field-label" htmlFor="updated-decklist">
                    Updated decklist preview
                  </label>
                  <textarea
                    id="updated-decklist"
                    className="deck-textarea export-textarea"
                    readOnly
                    value={updatedDecklist}
                    rows={8}
                  />
                </div>
              )}
            </>
          ) : null}
        </section>

        <section className="panel import-panel" aria-labelledby="import-title">
          <div className="section-heading">
            <div className="section-number">4</div>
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
            <div className="section-number">5</div>
            <div>
              <p className="eyebrow">LOCAL INVENTORY</p>
              <h3>Collection</h3>
            </div>
          </div>
          <div className="collection-search">
            <h4>Quick add a card</h4>
            <p className="helper-text">
              Search by name, choose the printing you own, then add its quantity.
              Up to 20 recent printings are shown; only the card name is sent to
              Scryfall.
            </p>
            <form
              className="collection-search-form"
              onSubmit={(event) => {
                event.preventDefault();
                void handleCollectionSearch();
              }}
            >
              <div>
                <label className="field-label" htmlFor="collection-search-term">
                  Card name
                </label>
                <input
                  id="collection-search-term"
                  className="deck-name-input"
                  type="search"
                  autoComplete="off"
                  value={collectionSearchTerm}
                  onChange={(event) => {
                    setCollectionSearchTerm(event.currentTarget.value);
                    setCollectionSearchResults([]);
                    setSelectedCollectionCard(null);
                    setCollectionSearchAttempted(false);
                  }}
                  placeholder="e.g. Sol Ring"
                  disabled={!runtimeAvailable || activeTask !== null}
                />
              </div>
              <button
                className="button button-secondary"
                type="submit"
                disabled={
                  !runtimeAvailable ||
                  activeTask !== null ||
                  collectionSearchTerm.trim().length < 2
                }
              >
                {activeTask === "collection-search" ? "Searching…" : "Search"}
              </button>
            </form>
            {collectionSearchAttempted && collectionSearchResults.length === 0 && (
              <p className="search-empty" role="status">
                No matching printings found. Try another part of the card name.
              </p>
            )}
            {collectionSearchResults.length > 0 && (
              <div className="collection-search-results" aria-label="Card printings">
                {collectionSearchResults.map((card) => (
                  <button
                    className={`collection-search-result ${selectedCollectionCard?.scryfallId === card.scryfallId ? "is-selected" : ""}`}
                    key={card.scryfallId}
                    type="button"
                    aria-pressed={selectedCollectionCard?.scryfallId === card.scryfallId}
                    onClick={() => setSelectedCollectionCard(card)}
                  >
                    <strong>{card.name}</strong>
                    <span>
                      {card.setCode.toUpperCase()} · #{card.collectorNumber}
                    </span>
                  </button>
                ))}
              </div>
            )}
            {selectedCollectionCard && (
              <div className="single-card-entry">
                <div className="selected-printing">
                  Selected: <strong>{selectedCollectionCard.name}</strong>
                  {" · "}
                  {selectedCollectionCard.setCode.toUpperCase()} #
                  {selectedCollectionCard.collectorNumber}
                </div>
                <div className="single-card-fields">
                  <label>
                    Quantity
                    <input
                      type="number"
                      min="1"
                      step="1"
                      value={singleAddQuantity}
                      onChange={(event) =>
                        setSingleAddQuantity(event.currentTarget.value)
                      }
                      disabled={activeTask !== null}
                    />
                  </label>
                  <label>
                    Condition
                    <select
                      value={singleAddCondition}
                      onChange={(event) =>
                        setSingleAddCondition(event.currentTarget.value)
                      }
                      disabled={activeTask !== null}
                    >
                      {[
                        "Near Mint",
                        "Lightly Played",
                        "Moderately Played",
                        "Heavily Played",
                        "Damaged",
                      ].map((condition) => (
                        <option key={condition} value={condition}>
                          {condition}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label>
                    Language
                    <select
                      value={singleAddLanguage}
                      onChange={(event) =>
                        setSingleAddLanguage(event.currentTarget.value)
                      }
                      disabled={activeTask !== null}
                    >
                      {[
                        "English",
                        "Chinese Simplified",
                        "Chinese Traditional",
                        "French",
                        "German",
                        "Italian",
                        "Japanese",
                        "Korean",
                        "Portuguese",
                        "Russian",
                        "Spanish",
                      ].map((language) => (
                        <option key={language} value={language}>
                          {language}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="single-card-foil">
                    <input
                      type="checkbox"
                      checked={singleAddFoil}
                      onChange={(event) =>
                        setSingleAddFoil(event.currentTarget.checked)
                      }
                      disabled={activeTask !== null}
                    />
                    Foil
                  </label>
                  <button
                    className="button button-primary"
                    onClick={() => void handleSingleCardAdd()}
                    disabled={activeTask !== null}
                    type="button"
                  >
                    {activeTask === "collection-add"
                      ? "Adding…"
                      : "Add to collection"}
                  </button>
                </div>
              </div>
            )}
          </div>
          {collection.length === 0 ? (
            <div className="empty-state">
              <div className="empty-icon" aria-hidden="true">✦</div>
              <h4>Your collection will appear here</h4>
              <p>Search for a card above or import a CSV to see owned cards and quantities.</p>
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

        <dialog
          ref={settingsDialog}
          className="settings-dialog"
          aria-labelledby="settings-title"
          onClose={() => setSettingsOpen(false)}
          onCancel={() => setSettingsOpen(false)}
        >
          <div className="settings-dialog-heading">
            <div>
              <p className="eyebrow">LOCAL STORAGE</p>
              <h2 id="settings-title">Settings</h2>
            </div>
            <button
              className="button button-quiet"
              onClick={() => setSettingsOpen(false)}
              type="button"
            >
              Close
            </button>
          </div>
          <p>
            Collection data, cached Scryfall data, and database backups are
            stored in this folder. Saved deck files use its <code>decks</code>{" "}
            subfolder.
          </p>
          <dl className="settings-paths">
            <div>
              <dt>Data folder</dt>
              <dd>{appSettings?.dataFolder ?? "Loading…"}</dd>
            </div>
            <div>
              <dt>Database</dt>
              <dd>{appSettings?.databasePath ?? "Loading…"}</dd>
            </div>
            <div>
              <dt>Deck files</dt>
              <dd>{appSettings?.decksFolder ?? "Loading…"}</dd>
            </div>
          </dl>
          <p className="helper-text">
            Changing folders copies and verifies the current database, then
            switches the app to the copy. The original remains untouched.
          </p>
          <button
            className="button button-primary"
            onClick={() => void handleChangeDataFolder()}
            disabled={!appSettings || activeTask !== null}
            type="button"
          >
            {activeTask === "data-folder" ? "Copying database…" : "Change data folder"}
          </button>
        </dialog>

        <footer className="page-footer">
          <span>Commander Collection Swap Planner</span>
          <span>Phase 3 · Explainable swap suggestions</span>
        </footer>
      </main>
    </div>
  );
}

export default App;
