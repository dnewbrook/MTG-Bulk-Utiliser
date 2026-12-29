import Papa from "papaparse";

export interface ResolvedCard {
  rowId: string;
  scryfallId: string;
  oracleId: string;
  name: string;
  setCode: string;
  collectorNumber: string;
}

export interface CollectionDraftRow {
  rowId: string;
  name: string;
  scryfallId: string;
  setCode: string;
  setName: string;
  collectorNumber: string;
  quantity: number;
  foil: boolean;
  rarity: string;
  manaBoxId: string;
  purchasePrice: string;
  purchasePriceCurrency: string;
  misprint: boolean;
  altered: boolean;
  signed: boolean;
  condition: string;
  language: string;
  proxy: boolean;
  added: string;
  errors: string[];
  resolutionError?: string;
  resolvedCard?: ResolvedCard;
}

export interface CollectionCsvResult {
  rows: CollectionDraftRow[];
  fileErrors: string[];
}

const booleanValues: Record<string, boolean> = {
  true: true,
  false: false,
  yes: true,
  no: false,
  y: true,
  n: false,
  "1": true,
  "0": false,
};

function readField(
  row: Record<string, string>,
  normalizedFields: Map<string, string>,
  name: string,
): string {
  const field = normalizedFields.get(name.toLowerCase());
  return field ? (row[field] ?? "").trim() : "";
}

function readBoolean(value: string, label: string, errors: string[]): boolean {
  if (!value) {
    return false;
  }
  const parsed = booleanValues[value.toLowerCase()];
  if (parsed === undefined) {
    errors.push(`${label} must be true/false, yes/no, or 1/0.`);
    return false;
  }
  return parsed;
}

export function parseCollectionCsv(text: string): CollectionCsvResult {
  const parsed = Papa.parse<Record<string, string>>(text, {
    header: true,
    skipEmptyLines: "greedy",
    transformHeader: (header) => header.trim(),
  });
  const fileErrors = parsed.errors.map(
    (error) => `CSV row ${(error.row ?? 0) + 2}: ${error.message}`,
  );
  const fields = parsed.meta.fields ?? [];
  const normalizedFields = new Map(
    fields.map((field) => [field.toLowerCase(), field]),
  );
  const requiredFields = ["name", "quantity"];
  const missingFields = requiredFields.filter(
    (field) => !normalizedFields.has(field),
  );

  if (missingFields.length > 0) {
    fileErrors.push(
      `Missing required column${missingFields.length > 1 ? "s" : ""}: ${missingFields.join(", ")}.`,
    );
    return { rows: [], fileErrors };
  }

  const rows = parsed.data
    .map((rawRow, index): CollectionDraftRow | null => {
      const row = rawRow ?? {};
      if (Object.values(row).every((value) => !String(value ?? "").trim())) {
        return null;
      }

      const errors: string[] = [];
      const name = readField(row, normalizedFields, "name");
      const rawQuantity = readField(row, normalizedFields, "quantity");
      const quantity = /^\d+$/.test(rawQuantity) ? Number(rawQuantity) : 0;
      if (!name) {
        errors.push("Card name is required.");
      }
      if (!quantity || !Number.isSafeInteger(quantity)) {
        errors.push("Quantity must be a positive whole number.");
      }

      const foil = readBoolean(
        readField(row, normalizedFields, "foil"),
        "Foil",
        errors,
      );
      const misprint = readBoolean(
        readField(row, normalizedFields, "misprint"),
        "Misprint",
        errors,
      );
      const altered = readBoolean(
        readField(row, normalizedFields, "altered"),
        "Altered",
        errors,
      );
      const signed = readBoolean(
        readField(row, normalizedFields, "signed"),
        "Signed",
        errors,
      );
      const proxy = readBoolean(
        readField(row, normalizedFields, "proxy"),
        "Proxy",
        errors,
      );

      return {
        rowId: String(index + 2),
        name,
        scryfallId: readField(row, normalizedFields, "scryfall id"),
        setCode: readField(row, normalizedFields, "set code"),
        setName: readField(row, normalizedFields, "set name"),
        collectorNumber: readField(row, normalizedFields, "collector number"),
        quantity,
        foil,
        rarity: readField(row, normalizedFields, "rarity"),
        manaBoxId: readField(row, normalizedFields, "manabox id"),
        purchasePrice: readField(row, normalizedFields, "purchase price"),
        purchasePriceCurrency: readField(
          row,
          normalizedFields,
          "purchase price currency",
        ),
        misprint,
        altered,
        signed,
        condition: readField(row, normalizedFields, "condition") || "Near Mint",
        language: readField(row, normalizedFields, "language") || "English",
        proxy,
        added: readField(row, normalizedFields, "added"),
        errors,
      };
    })
    .filter((row): row is CollectionDraftRow => row !== null);

  if (rows.length === 0 && fileErrors.length === 0) {
    fileErrors.push("The CSV contains no collection rows.");
  }
  return { rows, fileErrors };
}
