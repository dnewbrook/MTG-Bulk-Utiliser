import { describe, expect, it } from "vitest";
import {
  buildUpdatedDecklist,
  canSelectSwap,
  type SavedDeckEntry,
  type SwapRecommendation,
} from "./recommendations";

function suggestion(
  cutEntryOrder: number,
  addOracleId: string,
  availableCopies: number,
  basicLand = false,
): SwapRecommendation {
  return {
    cutEntryOrder,
    cutScryfallId: `cut-${cutEntryOrder}`,
    cutName: `Cut ${cutEntryOrder}`,
    cutManaValue: 2,
    addOracleId,
    addScryfallId: `add-${addOracleId}`,
    addName: `Add ${addOracleId}`,
    addManaValue: 2,
    availableCopies,
    basicLand,
    sharedTags: [],
    priorityTags: [],
  };
}

describe("recommendation selection and export", () => {
  it("does not allocate an owned copy twice or exceed singleton rules", () => {
    const first = suggestion(1, "owned-card", 3);
    const second = suggestion(2, "owned-card", 3);
    const basicLand = suggestion(3, "forest", 2, true);
    const secondBasicLand = suggestion(4, "forest", 2, true);
    const thirdBasicLand = suggestion(5, "forest", 2, true);

    expect(canSelectSwap(first, [])).toBe(true);
    expect(canSelectSwap(second, [first])).toBe(false);
    expect(canSelectSwap(basicLand, [first])).toBe(true);
    expect(canSelectSwap(secondBasicLand, [first, basicLand])).toBe(true);
    expect(
      canSelectSwap(thirdBasicLand, [first, basicLand, secondBasicLand]),
    ).toBe(false);
  });

  it("exports selected swaps without mutating the saved deck entries", () => {
    const entries: SavedDeckEntry[] = [
      {
        entryOrder: 0,
        scryfallId: "commander-id",
        oracleId: "commander",
        name: "Green Commander",
        section: "commander",
        quantity: 1,
        setCode: "tst",
        collectorNumber: "1",
        colorIdentity: ["G"],
        manaValue: 3,
        typeLine: "Creature",
        commanderLegality: "legal",
      },
      {
        entryOrder: 1,
        scryfallId: "cut-id",
        oracleId: "cut",
        name: "Cut Card",
        section: "mainboard",
        quantity: 2,
        setCode: "tst",
        collectorNumber: "2",
        colorIdentity: ["G"],
        manaValue: 2,
        typeLine: "Creature",
        commanderLegality: "legal",
      },
      {
        entryOrder: 2,
        scryfallId: "side-id",
        oracleId: "side",
        name: "Sideboard Card",
        section: "sideboard",
        quantity: 1,
        setCode: "tst",
        collectorNumber: "3",
        colorIdentity: [],
        manaValue: 0,
        typeLine: "Land",
        commanderLegality: "legal",
      },
    ];
    const updated = buildUpdatedDecklist(entries, [suggestion(1, "owned", 1)]);

    expect(updated).toBe(
      [
        "Commander",
        "1 Green Commander",
        "Mainboard",
        "1 Cut Card",
        "1 Add owned",
        "Sideboard",
        "1 Sideboard Card",
      ].join("\n"),
    );
    expect(entries[1].quantity).toBe(2);
  });

  it("rejects multiple replacements for the same deck line", () => {
    const entries: SavedDeckEntry[] = [
      {
        entryOrder: 1,
        scryfallId: "cut-id",
        oracleId: "cut",
        name: "Cut Card",
        section: "mainboard",
        quantity: 2,
        setCode: "tst",
        collectorNumber: "1",
        colorIdentity: [],
        manaValue: 1,
        typeLine: "Creature",
        commanderLegality: "legal",
      },
    ];

    expect(() =>
      buildUpdatedDecklist(entries, [
        suggestion(1, "owned-a", 1),
        suggestion(1, "owned-b", 1),
      ]),
    ).toThrow("Only one replacement can be selected for each deck line.");
  });
});
