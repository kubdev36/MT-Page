/**
 * A table as Excel opens it: a BOM (so the accents show), every cell quoted, CRLF between lines.
 * A cell starting with = + - @ (or a tab, a CR) would be read as a formula: an apostrophe goes first, which Excel
 * shows as text and hides. Names (of staff, of labels) are written by people, so they could start with one.
 */
export function toCsv(lines: string[][]): string {
  return `\uFEFF${lines.map((l) => l.map(cell).join(",")).join("\r\n")}`;
}

function cell(x: string): string {
  const text = /^[=+\-@\t\r]/.test(x) ? `'${x}` : x;
  return `"${text.replaceAll('"', '""')}"`;
}
