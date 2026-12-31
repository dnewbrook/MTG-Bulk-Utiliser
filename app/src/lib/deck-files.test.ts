import { describe, expect, it } from "vitest";
import type { SavedDeck } from "./recommendations";
import {
  deckFileStem,
  formatDecklist,
  parseNativeDeck,
  serializeNativeDeck,
} from "./deck-files";

const deck: SavedDeck = {
  deckId: 7,
  name: "Sample / Deck",
  entries: [
    {
      entryOrder: 0,
      scryfallId: "commander-print",
      oracleId: "commander-oracle",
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
      scryfallId: "ring-print",
      oracleId: "ring-oracle",
      name: "Sol Ring",
      section: "mainboard",
      quantity: 1,
      setCode: "tst",
      collectorNumber: "2",
      colorIdentity: [],
      manaValue: 1,
      typeLine: "Artifact",
      commanderLegality: "legal",
    },
  ],
};

describe("deck files", () => {
  it("round-trips an app-native deck with exact printing identity", () => {
    expect(parseNativeDeck(serializeNativeDeck(deck))).toEqual({
      format: "mtg-bulk-utiliser-deck",
      version: 1,
      name: deck.name,
      entries: deck.entries.map(
        ({ scryfallId, oracleId, name, section, quantity, setCode, collectorNumber }) => ({
          scryfallId,
          oracleId,
          name,
          section,
          quantity,
          setCode,
          collectorNumber,
        }),
      ),
    });
  });

  it("formats a text list with deck sections and printing annotations", () => {
    expect(formatDecklist(deck)).toBe(
      [
        "Commander",
        "1 Green Commander (TST) 1",
        "Mainboard",
        "1 Sol Ring (TST) 2",
        "",
      ].join("\n"),
    );
  });

  it("rejects unsupported native file versions and unsafe quantities", () => {
    const nativeFile = parseNativeDeck(serializeNativeDeck(deck));
    const unsupported = JSON.stringify({ ...nativeFile, version: 2 });
    expect(() => parseNativeDeck(unsupported)).toThrow(
      "unsupported format version",
    );

    const invalidQuantity = {
      ...nativeFile,
      entries: nativeFile.entries.map((entry, index) =>
        index === 0 ? { ...entry, quantity: 0 } : entry,
      ),
    };
    expect(() => parseNativeDeck(JSON.stringify(invalidQuantity))).toThrow(
      "invalid quantity",
    );
  });

  it("makes names safe to use as filenames", () => {
    expect(deckFileStem(' My: Deck / One? ')).toBe("My- Deck - One-");
    expect(deckFileStem("   ")).toBe("Commander deck");
  });
});
