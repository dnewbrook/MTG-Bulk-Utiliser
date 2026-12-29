import { describe, expect, it } from "vitest";
import { parseDecklist } from "./deck-import";

describe("parseDecklist", () => {
  it("parses quantities, printing annotations, sections, and commander markers", () => {
    const result = parseDecklist(
      [
        "# exported deck",
        "Commander",
        "1x Muldrotha, the Gravetide (DOM) 199 *CMDR*",
        "Mainboard",
        "1 Sol Ring",
        "2 Arcane Signet [CMM] 378",
        "Sideboard:",
        "1 Forest",
      ].join("\n"),
    );

    expect(result.errors).toEqual([]);
    expect(result.rows).toHaveLength(4);
    expect(result.rows[0]).toMatchObject({
      name: "Muldrotha, the Gravetide",
      quantity: 1,
      section: "commander",
      setCode: "dom",
      collectorNumber: "199",
    });
    expect(result.rows[1]).toMatchObject({
      name: "Sol Ring",
      quantity: 1,
      section: "mainboard",
    });
    expect(result.rows[2]).toMatchObject({
      name: "Arcane Signet",
      quantity: 2,
      setCode: "cmm",
      collectorNumber: "378",
    });
    expect(result.rows[3]).toMatchObject({
      name: "Forest",
      section: "sideboard",
    });
  });

  it("keeps malformed non-comment lines visible with a line-specific error", () => {
    const result = parseDecklist("1 Sol Ring\nnot a card line\n");

    expect(result.rows).toHaveLength(2);
    expect(result.rows[1]).toMatchObject({
      lineNumber: 2,
      rawLine: "not a card line",
      errors: [expect.stringContaining("Expected a quantity")],
    });
  });

  it("reports empty or comment-only lists", () => {
    expect(parseDecklist("\n# no cards\n// exported by a deck builder").errors).toEqual([
      "No card lines were found in the pasted list.",
    ]);
  });

  it("rejects zero and unsafe quantities", () => {
    const result = parseDecklist("0 Forest\n99999999999999999999 Forest");

    expect(result.rows[0].errors).toContain(
      "Quantity must be a positive whole number.",
    );
    expect(result.rows[1].errors).toContain(
      "Quantity must be a positive whole number.",
    );
  });
});
