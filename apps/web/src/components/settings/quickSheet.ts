import type { QuickGroup, QuickMessageInput } from "@/lib/api";
import { fold } from "@/lib/search";

/** Columns of the spreadsheet, in this order. Then "Tin nhắn con 1", "Tin nhắn con 2", … */
const COLUMNS = ["Phím tắt", "Tiêu đề", "Danh mục", "Thứ tự", "Tin nhắn", "Màu nền", "Màu chữ", "Trạng thái", "Ưu tiên gửi"] as const;
const WIDTHS = [12, 30, 18, 8, 60, 10, 10, 11, 12];
const CHILD = "Tin nhắn con";
const ON = "Bật";
const OFF = "Tắt";
const IMAGES_FIRST = "Ảnh trước";
const TEXT_FIRST = "Chữ trước";

/** Rows and column widths for writeXlsx. Pictures and files are not in it. */
export function toSheet(group: QuickGroup | null): { rows: string[][]; widths: number[] } {
  const messages = group?.messages ?? [];
  const children = Math.max(2, ...messages.map((m) => m.children.length));
  const header = [...COLUMNS, ...Array.from({ length: children }, (_, i) => `${CHILD} ${i + 1}`)];
  const rows = messages.map((m) => [
    m.shortcut ? `/${m.shortcut}` : "",
    m.title,
    m.category ?? "",
    String(m.position),
    m.content,
    m.background,
    m.color,
    m.enabled ? ON : OFF,
    m.textFirst ? TEXT_FIRST : IMAGES_FIRST,
    ...Array.from({ length: children }, (_, i) => m.children[i]?.content ?? ""),
  ]);
  return { rows: [header, ...rows], widths: [...WIDTHS, ...Array<number>(children).fill(40)] };
}

export type SheetRow = { line: number; input?: QuickMessageInput; error?: string };

const HEX = /^#[0-9a-f]{6}$/i;

/** The first row names the columns; they may be in any order. */
export function fromSheet(rows: string[][]): SheetRow[] {
  const [header = [], ...body] = rows;
  const at = (name: string) => header.findIndex((h) => fold(h.trim()) === fold(name));
  const index = Object.fromEntries(COLUMNS.map((c) => [c, at(c)])) as Record<(typeof COLUMNS)[number], number>;
  const children = header.flatMap((h, i) => (fold(h).startsWith(fold(CHILD)) ? [i] : []));
  if (index["Tiêu đề"] < 0 || index["Tin nhắn"] < 0) return [{ line: 1, error: 'cần có cột "Tiêu đề" và "Tin nhắn"' }];
  const seen = new Map<string, number>();
  return body.map((row, i) => {
    const line = i + 2;
    const cell = (c: number) => (c >= 0 ? (row[c] ?? "").trim() : "");
    const title = cell(index["Tiêu đề"]);
    const content = cell(index["Tin nhắn"]);
    const shortcut = cell(index["Phím tắt"]).replace(/^\//, "").toLowerCase();
    const position = cell(index["Thứ tự"]);
    const background = cell(index["Màu nền"]) || "#0d7bff";
    const color = cell(index["Màu chữ"]) || "#ffffff";
    if (!title) return { line, error: "thiếu tiêu đề" };
    if (!content) return { line, error: "thiếu tin nhắn" };
    if (shortcut && !/^[0-9a-z_-]{1,20}$/.test(shortcut)) return { line, error: `phím tắt "${shortcut}" chỉ được có chữ không dấu, số, - và _` };
    if (shortcut && seen.has(shortcut)) return { line, error: `phím tắt /${shortcut} trùng dòng ${seen.get(shortcut)}` };
    if (position && !/^\d{1,5}$/.test(position)) return { line, error: "thứ tự phải là số từ 0 đến 99999" };
    if (!HEX.test(background) || !HEX.test(color)) return { line, error: "màu phải có dạng #1a2b3c" };
    if (shortcut) seen.set(shortcut, line);
    return {
      line,
      input: {
        shortcut: shortcut || null,
        title,
        category: cell(index["Danh mục"]) || null,
        position: position ? Number(position) : undefined,
        content,
        background,
        color,
        enabled: fold(cell(index["Trạng thái"])) !== fold(OFF),
        textFirst: fold(cell(index["Ưu tiên gửi"])) === fold(TEXT_FIRST),
        attachmentIds: [],
        children: children.map(cell).filter(Boolean).map((c) => ({ content: c, attachmentIds: [] })),
      },
    };
  });
}
