export function formatTimestamp(iso: string | null | undefined): string {
  if (!iso) {
    return "—";
  }
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return iso;
  }
  return date.toLocaleString(undefined, {
    year: "numeric",
    month: "short",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

export function formatCellValue(value: unknown): { text: string; isNull: boolean; isMono: boolean } {
  if (value === null || value === undefined) {
    return { text: "NULL", isNull: true, isMono: true };
  }
  if (typeof value === "number" || typeof value === "boolean") {
    return { text: String(value), isNull: false, isMono: true };
  }
  if (typeof value === "string") {
    return { text: value, isNull: false, isMono: false };
  }
  try {
    return { text: JSON.stringify(value), isNull: false, isMono: true };
  } catch {
    return { text: String(value), isNull: false, isMono: true };
  }
}

export function formatJsonPretty(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

export function slugifyTitle(title: string): string {
  return title
    .toLowerCase()
    .trim()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 64);
}
