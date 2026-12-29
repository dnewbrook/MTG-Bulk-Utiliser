import { describe, expect, it } from "vitest";
import { parseCollectionCsv } from "./collection-import";

describe("parseCollectionCsv", () => {
  it("reads the ManaBox-style headers and preserves quoted CSV values", () => {
    const result = parseCollectionCsv(
      [
        "Name,Set code,Set name,Collector number,Foil,Rarity,Quantity,ManaBox ID,Scryfall ID,Purchase price,Misprint,Altered,Signed,Condition,Language,Proxy,Purchase price currency,Added",
        '"Sol Ring",C21,"Commander, 2021",263,false,Uncommon,2,123,card-id,1.25,false,false,false,Near Mint,English,false,USD,2024-01-01',
      ].join("\n"),
    );

    expect(result.fileErrors).toEqual([]);
    expect(result.rows).toHaveLength(1);
    expect(result.rows[0]).toMatchObject({
      name: "Sol Ring",
      setName: "Commander, 2021",
      quantity: 2,
      scryfallId: "card-id",
      foil: false,
      condition: "Near Mint",
    });
  });

  it("rejects missing columns, invalid quantities, and invalid boolean values", () => {
    const missing = parseCollectionCsv("Name,Set code\nSol Ring,C21");
    expect(missing.fileErrors[0]).toContain("Missing required column");

    const invalid = parseCollectionCsv(
      "Name,Quantity,Foil\nSol Ring,1.5,sometimes",
    );
    expect(invalid.rows[0].errors).toContain(
      "Quantity must be a positive whole number.",
    );
    expect(invalid.rows[0].errors).toContain(
      "Foil must be true/false, yes/no, or 1/0.",
    );
  });
});
