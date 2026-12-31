import type { DeckSection, SavedDeck } from "./recommendations";

export interface NativeDeckFileEntry {
  scryfallId: string;
  oracleId: string;
  name: string;
  section: DeckSection;
  quantity: number;
  setCode: string;
  collectorNumber: string;
}

export interface NativeDeckFile {
  format: "mtg-bulk-utiliser-deck";
  version: 1;
  name: string;
  entries: NativeDeckFileEntry[];
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isDeckSection(value: unknown): value is DeckSection {
  return (
    value === "commander" ||
    value === "mainboard" ||
    value === "sideboard"
  );
}

export function serializeNativeDeck(deck: SavedDeck): string {
  const file: NativeDeckFile = {
    format: "mtg-bulk-utiliser-deck",
    version: 1,
    name: deck.name,
    entries: deck.entries.map((entry) => ({
      scryfallId: entry.scryfallId,
      oracleId: entry.oracleId,
      name: entry.name,
      section: entry.section,
      quantity: entry.quantity,
      setCode: entry.setCode,
      collectorNumber: entry.collectorNumber,
    })),
  };
  return `${JSON.stringify(file, null, 2)}\n`;
}

export function parseNativeDeck(text: string): NativeDeckFile {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    throw new Error("The selected file is not valid JSON.");
  }
  if (!isRecord(value) || value.format !== "mtg-bulk-utiliser-deck") {
    throw new Error("The selected JSON file is not a Commander planner deck.");
  }
  if (value.version !== 1) {
    throw new Error("This deck file uses an unsupported format version.");
  }
  if (typeof value.name !== "string" || !value.name.trim()) {
    throw new Error("The deck file needs a deck name.");
  }
  if (!Array.isArray(value.entries) || value.entries.length === 0) {
    throw new Error("The deck file contains no card entries.");
  }

  const entries = value.entries.map((entry, index): NativeDeckFileEntry => {
    if (!isRecord(entry)) {
      throw new Error(`Deck file entry ${index + 1} is invalid.`);
    }
    if (
      typeof entry.scryfallId !== "string" ||
      !entry.scryfallId.trim() ||
      typeof entry.oracleId !== "string" ||
      !entry.oracleId.trim() ||
      typeof entry.name !== "string" ||
      !entry.name.trim()
    ) {
      throw new Error(`Deck file entry ${index + 1} is missing card identity.`);
    }
    if (!isDeckSection(entry.section)) {
      throw new Error(`Deck file entry ${index + 1} has an invalid section.`);
    }
    if (
      typeof entry.quantity !== "number" ||
      !Number.isSafeInteger(entry.quantity) ||
      entry.quantity <= 0
    ) {
      throw new Error(`Deck file entry ${index + 1} has an invalid quantity.`);
    }
    if (
      typeof entry.setCode !== "string" ||
      typeof entry.collectorNumber !== "string"
    ) {
      throw new Error(`Deck file entry ${index + 1} has invalid printing details.`);
    }
    return {
      scryfallId: entry.scryfallId,
      oracleId: entry.oracleId,
      name: entry.name,
      section: entry.section,
      quantity: entry.quantity,
      setCode: entry.setCode,
      collectorNumber: entry.collectorNumber,
    };
  });

  return {
    format: "mtg-bulk-utiliser-deck",
    version: 1,
    name: value.name.trim(),
    entries,
  };
}

export function formatDecklist(deck: SavedDeck): string {
  const sectionsInOrder: Array<[DeckSection, string]> = [
    ["commander", "Commander"],
    ["mainboard", "Mainboard"],
    ["sideboard", "Sideboard"],
  ];
  const lines: string[] = [];
  for (const [section, heading] of sectionsInOrder) {
    const entries = deck.entries.filter((entry) => entry.section === section);
    if (entries.length === 0 && section !== "mainboard") {
      continue;
    }
    lines.push(heading);
    for (const entry of entries) {
      const printing =
        entry.setCode && entry.collectorNumber
          ? ` (${entry.setCode.toUpperCase()}) ${entry.collectorNumber}`
          : "";
      lines.push(`${entry.quantity} ${entry.name}${printing}`);
    }
  }
  return `${lines.join("\n")}\n`;
}

export function deckFileStem(name: string): string {
  const stem = name
    .trim()
    .replace(/[<>:"/\\|?*\u0000-\u001f]/g, "-")
    .replace(/\s+/g, " ")
    .slice(0, 100);
  return stem || "Commander deck";
}
