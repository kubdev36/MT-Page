const PALETTE = ["bg-sky-500", "bg-emerald-500", "bg-amber-500", "bg-rose-500", "bg-violet-500", "bg-teal-500", "bg-orange-500", "bg-indigo-500"];

function hash(s: string) {
  let h = 0;
  for (const ch of s) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  return h;
}

export function avatarColor(id: string) {
  return PALETTE[hash(id) % PALETTE.length];
}

/** "t04-cust-019" -> "19", "Nguyen Van A" -> "NA". Mock ids have no real names. */
export function initials(name: string) {
  const parts = name.split(/[\s\-_]+/).filter(Boolean);
  const last = parts.at(-1) ?? "?";
  if (/^\d+$/.test(last)) return String(Number(last)).slice(-2);
  return ((parts[0]?.[0] ?? "") + (parts.length > 1 ? last[0] : "")).toUpperCase();
}

export function channelLabel(channelId: string) {
  return `Zalo OA giả lập · ${channelId}`;
}

export function relativeTime(iso: string | null, now = Date.now()) {
  if (!iso) return "";
  const s = Math.max(0, Math.round((now - new Date(iso).getTime()) / 1000));
  if (s < 60) return "vừa xong";
  if (s < 3600) return `${Math.floor(s / 60)} phút trước`;
  if (s < 86_400) return `${Math.floor(s / 3600)} giờ trước`;
  return `${Math.floor(s / 86_400)} ngày trước`;
}

export function clockTime(iso: string | null) {
  if (!iso) return "";
  return new Date(iso).toLocaleTimeString("vi-VN", { hour: "2-digit", minute: "2-digit" });
}

export function dayLabel(iso: string) {
  const d = new Date(iso);
  if (d.toDateString() === new Date().toDateString()) return "Hôm nay";
  return d.toLocaleDateString("vi-VN", { weekday: "long", day: "2-digit", month: "2-digit", year: "numeric" });
}

export function fullTime(iso: string | null) {
  return iso ? new Date(iso).toLocaleString("vi-VN") : "—";
}

/** "0:06", "12:40" */
export function playTime(seconds: number) {
  const s = Math.floor(seconds);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** "820 B", "37.97 KB", "4.20 MB" */
export function fileSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(2)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(2)} MB`;
}

/** "15/12 12:07" */
export function shortDateTime(iso: string) {
  const d = new Date(iso);
  // Not toLocaleDateString: without a year vi-VN gives "15-12".
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(d.getDate())}/${two(d.getMonth() + 1)} ${clockTime(iso)}`;
}
