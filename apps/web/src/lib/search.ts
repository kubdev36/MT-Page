/** Without accents or case, like the backend's SQL `search_text`: "Sửa màn hình" -> "sua man hinh". */
export const fold = (s: string) =>
  s
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/[đĐ]/g, "d")
    .toLowerCase();

const LEAD = 24;

/** The text around the first match, split for highlighting. `null` = no match. */
export function excerpt(content: string, needle: string): [before: string, match: string, after: string] | null {
  const text = [...content.normalize("NFC").replace(/\s+/g, " ")];
  const wanted = fold(needle.trim().replace(/\s+/g, " "));
  // A character can fold to none or several: `from[i]` = the character that gave the i-th folded one.
  const from: number[] = [];
  let folded = "";
  text.forEach((c, i) => {
    const f = fold(c);
    for (let k = 0; k < f.length; k++) from.push(i);
    folded += f;
  });
  const at = folded.indexOf(wanted);
  if (!wanted || at < 0) return null;
  const start = from[at];
  const end = from[at + wanted.length - 1] + 1;
  const lead = Math.max(0, start - LEAD);
  return [(lead > 0 ? "…" : "") + text.slice(lead, start).join(""), text.slice(start, end).join(""), text.slice(end).join("")];
}
