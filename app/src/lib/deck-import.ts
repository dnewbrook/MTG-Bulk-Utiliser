export type DeckSection = "commander" | "mainboard" | "sideboard";

export interface DeckResolvedCard {
  rowId: string;
  scryfallId: string;
  oracleId: string;
  name: string;
  setCode: string;
  collectorNumber: string;
  colorIdentity: string[];
  manaValue: number | null;
  typeLine: string | null;
  commanderLegality: string | null;
}

export interface DeckDraftRow {
  rowId: string;
  lineNumber: number;
  rawLine: string;
  name: string;
  quantity: number;
  section: DeckSection;
  setCode: string;
  collectorNumber: string;
  errors: string[];
  resolutionError?: string;
  resolvedCard?: DeckResolvedCard;
}

export interface DeckParseResult {
  rows: DeckDraftRow[];
  errors: string[];
}

const sectionNames: Record<string, DeckSection> = {
  commander: "commander",
  commanders: "commander",
  main: "mainboard",
  mainboard: "mainboard",
  deck: "mainboard",
  sideboard: "sideboard",
};

function parseSectionHeading(line: string): DeckSection | undefined {
  const heading = line
    .replace(/^[=-]+\s*|\s*[=-]+$/g, "")
    .replace(/^\/\/\s*/, "")
    .replace(/:\s*$/, "")
    .trim()
    .toLowerCase();
  return sectionNames[heading];
}

function extractPrintingAnnotation(cardName: string): {
  name: string;
  setCode: string;
  collectorNumber: string;
} {
  const annotation =
    /^(.*?)\s+(?:\(([A-Za-z0-9]{2,6})\)|\[([A-Za-z0-9]{2,6})\])\s+#?(\S+)$/;
  const match = cardName.match(annotation);
  if (!match) {
    return { name: cardName.trim(), setCode: "", collectorNumber: "" };
  }
  return {
    name: match[1].trim(),
    setCode: (match[2] ?? match[3]).toLowerCase(),
    collectorNumber: match[4],
  };
}

export function parseDecklist(text: string): DeckParseResult {
  const rows: DeckDraftRow[] = [];
  let section: DeckSection = "mainboard";

  for (const [index, rawLine] of text.split(/\r?\n/).entries()) {
    const trimmed = rawLine.trim();
    if (!trimmed || trimmed.startsWith("#")) {
      continue;
    }

    const heading = parseSectionHeading(trimmed);
    if (heading) {
      section = heading;
      continue;
    }
    if (trimmed.startsWith("//")) {
      continue;
    }

    const lineNumber = index + 1;
    const prefix = trimmed.match(/^(\d+)(?:\s*x)?\s+(.+)$/i);
    if (!prefix) {
      rows.push({
        rowId: String(lineNumber),
        lineNumber,
        rawLine,
        name: trimmed,
        quantity: 0,
        section,
        setCode: "",
        collectorNumber: "",
        errors: ['Expected a quantity followed by a card name, such as "1 Sol Ring".'],
      });
      continue;
    }

    let cardText = prefix[2].trim();
    const commanderMarked = /\s+\*CMDR\*$/i.test(cardText);
    if (commanderMarked) {
      cardText = cardText.replace(/\s+\*CMDR\*$/i, "").trim();
    }
    const printing = extractPrintingAnnotation(cardText);
    const quantity = Number(prefix[1]);
    const errors: string[] = [];
    if (!Number.isSafeInteger(quantity) || quantity <= 0) {
      errors.push("Quantity must be a positive whole number.");
    }
    if (!printing.name) {
      errors.push("Card name is required.");
    }

    rows.push({
      rowId: String(lineNumber),
      lineNumber,
      rawLine,
      name: printing.name,
      quantity,
      section: commanderMarked ? "commander" : section,
      setCode: printing.setCode,
      collectorNumber: printing.collectorNumber,
      errors,
    });
  }

  return {
    rows,
    errors: rows.length === 0 ? ["No card lines were found in the pasted list."] : [],
  };
}
