export type DeckSection = "commander" | "mainboard" | "sideboard";

export interface SavedDeckEntry {
  entryOrder: number;
  scryfallId: string;
  oracleId: string;
  name: string;
  section: DeckSection;
  quantity: number;
  setCode: string;
  collectorNumber: string;
  colorIdentity: string[];
  manaValue: number | null;
  typeLine: string | null;
  commanderLegality: string | null;
}

export interface SavedDeck {
  deckId: number;
  name: string;
  entries: SavedDeckEntry[];
}

export interface FunctionalTag {
  tagId: string;
  label: string;
  slug: string;
  cardCount: number;
}

export interface DeckTagCoverage {
  tagId: string;
  label: string;
  taggedCopies: number;
  taggedEntries: number;
  totalDeckCopies: number;
}

export interface RecommendationTag {
  tagId: string;
  label: string;
  weight: string;
  isPriority: boolean;
}

export interface SwapRecommendation {
  cutEntryOrder: number;
  cutScryfallId: string;
  cutName: string;
  cutManaValue: number | null;
  addOracleId: string;
  addScryfallId: string;
  addName: string;
  addManaValue: number | null;
  availableCopies: number;
  basicLand: boolean;
  sharedTags: RecommendationTag[];
  priorityTags: RecommendationTag[];
}

export interface RecommendationData {
  deckId: number;
  totalDeckCopies: number;
  functionalTags: FunctionalTag[];
  tagCoverage: DeckTagCoverage[];
  recommendations: SwapRecommendation[];
}

export function recommendationKey(recommendation: SwapRecommendation): string {
  return `${recommendation.cutEntryOrder}:${recommendation.addOracleId}`;
}

export function canSelectSwap(
  recommendation: SwapRecommendation,
  selected: SwapRecommendation[],
): boolean {
  if (
    selected.some(
      (item) => recommendationKey(item) === recommendationKey(recommendation),
    )
  ) {
    return true;
  }
  if (
    selected.some(
      (item) => item.cutEntryOrder === recommendation.cutEntryOrder,
    )
  ) {
    return false;
  }
  const allocatedCopies = selected
    .filter((item) => item.addOracleId === recommendation.addOracleId)
    .length;
  const selectionLimit = recommendation.basicLand
    ? recommendation.availableCopies
    : Math.min(recommendation.availableCopies, 1);
  return allocatedCopies < selectionLimit;
}

function formatEntry(quantity: number, name: string): string {
  return `${quantity} ${name}`;
}

export function buildUpdatedDecklist(
  entries: SavedDeckEntry[],
  selected: SwapRecommendation[],
): string {
  const cutsByEntry = new Map<number, number>();
  const additionsByCut = new Map<number, SwapRecommendation>();
  for (const swap of selected) {
    const cut = entries.find((entry) => entry.entryOrder === swap.cutEntryOrder);
    if (!cut || cut.section !== "mainboard") {
      throw new Error(`Swap cut entry ${swap.cutEntryOrder} is not in the mainboard.`);
    }
    const cutCount = (cutsByEntry.get(swap.cutEntryOrder) ?? 0) + 1;
    if (cutCount > cut.quantity) {
      throw new Error(`Selected swaps exceed the quantity of ${cut.name}.`);
    }
    if (additionsByCut.has(swap.cutEntryOrder)) {
      throw new Error("Only one replacement can be selected for each deck line.");
    }
    cutsByEntry.set(swap.cutEntryOrder, cutCount);
    additionsByCut.set(swap.cutEntryOrder, swap);
  }

  const output: string[] = [];
  for (const [section, heading] of [
    ["commander", "Commander"],
    ["mainboard", "Mainboard"],
    ["sideboard", "Sideboard"],
  ] as const) {
    const sectionEntries = entries.filter((entry) => entry.section === section);
    if (sectionEntries.length === 0 && section !== "mainboard") {
      continue;
    }
    output.push(heading);
    for (const entry of sectionEntries) {
      const quantity = entry.quantity - (cutsByEntry.get(entry.entryOrder) ?? 0);
      if (quantity > 0) {
        output.push(formatEntry(quantity, entry.name));
      }
      const addition = additionsByCut.get(entry.entryOrder);
      if (addition) {
        output.push(formatEntry(1, addition.addName));
      }
    }
  }
  return output.join("\n");
}
