import {
  ChevronDown,
  FileText,
  MessageSquareText,
  Settings,
  X,
} from "lucide-react";
import Link from "next/link";
import { useEffect, useRef } from "react";
import { Menu, MenuItem } from "@/components/settings/Menu";
import { mediaUrl, type QuickMessage } from "@/lib/api";
import { QUICK_SEARCH_BY, type QuickSearchBy, shortcutOf } from "@/lib/quick";
import { cn } from "@/lib/utils";
import { ComposerPanel } from "./ComposerPanel";

/**
 * Over the messages, as Vpage has it. Typed after "/" in the input, the input keeps the keys and passes the highlighted
 * one; typing in the search box goes on from there.
 */
export function QuickPicker({
  found,
  total,
  numbers,
  active,
  onActive,
  query,
  onQuery,
  by,
  onBy,
  categories,
  category,
  onCategory,
  pages,
  page,
  onPage,
  onPick,
  onClose,
}: {
  found: QuickMessage[];
  total: number;
  numbers: ReadonlyMap<number, string>;
  active: number;
  onActive: (i: number) => void;
  query: string;
  onQuery: (q: string) => void;
  by: QuickSearchBy;
  onBy: (by: QuickSearchBy) => void;
  categories: string[];
  category: string | null;
  onCategory: (c: string | null) => void;
  /** Those that have quick messages. */
  pages: string[];
  page: string;
  onPage: (page: string) => void;
  onPick: (m: QuickMessage) => void;
  onClose: () => void;
}) {
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    list.current?.children[active]?.scrollIntoView({ block: "nearest" });
  }, [active]);

  return (
    <ComposerPanel
      onClose={onClose}
      className="right-0 bottom-full left-0 flex max-h-[min(720px,calc(100vh-250px))] w-auto max-w-none flex-col rounded-md text-sm"
    >
      <div className="flex items-center gap-3 px-3 pt-3">
        <h3 className="flex-1 text-base font-medium">
          Tin nhắn nhanh ({total})
        </h3>
        <Menu
          className="flex items-center gap-1.5 text-slate-600 hover:text-zinc-900"
          panelClassName="right-0 min-w-40"
          button={
            <>
              Tìm kiếm theo{by !== "all" && `: ${QUICK_SEARCH_BY[by]}`}
              <ChevronDown className="size-4" />
            </>
          }
        >
          {(close) =>
            (Object.keys(QUICK_SEARCH_BY) as QuickSearchBy[]).map((b) => (
              <MenuItem
                key={b}
                onClick={() => {
                  close();
                  onBy(b);
                }}
              >
                <span
                  className={cn(b === by && "font-semibold text-[#0068ff]")}
                >
                  {QUICK_SEARCH_BY[b]}
                </span>
              </MenuItem>
            ))
          }
        </Menu>
        <Link
          href="/settings/quick-messages"
          title="Cài đặt tin nhắn nhanh"
          className="text-slate-500 hover:text-zinc-900"
        >
          <Settings className="size-4" />
        </Link>
        <button
          onClick={onClose}
          title="Đóng (Esc)"
          className="text-slate-500 hover:text-zinc-900"
        >
          <X className="size-5" />
        </button>
      </div>

      <div className="flex gap-2.5 px-3 pt-3">
        <input
          value={query}
          onChange={(e) => onQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              if (found.length > 0)
                onActive(
                  (active + (e.key === "ArrowDown" ? 1 : found.length - 1)) %
                    found.length,
                );
            } else if (
              e.key === "Enter" &&
              !e.nativeEvent.isComposing &&
              found[active]
            ) {
              e.preventDefault();
              onPick(found[active]);
            }
          }}
          placeholder="Tìm theo nội dung, phím tắt..."
          className="h-9 min-w-0 flex-1 rounded border border-slate-300 bg-slate-50 px-3 outline-none placeholder:text-slate-400 focus:border-[#0068ff] focus:bg-white"
        />
        <span className="relative">
          <select
            value={page}
            onChange={(e) => onPage(e.target.value)}
            title="Chọn page"
            className="h-9 w-44 appearance-none rounded border border-slate-300 bg-white pr-8 pl-3 outline-none focus:border-[#0068ff]"
          >
            {pages.length === 0 && <option value={page}>Chọn page</option>}
            {pages.map((p) => (
              <option key={p} value={p}>
                {p}
              </option>
            ))}
          </select>
          <ChevronDown className="pointer-events-none absolute top-2.5 right-2.5 size-4 text-slate-500" />
        </span>
      </div>

      {categories.length > 0 && (
        <div className="flex gap-2 overflow-x-auto px-3 pt-2.5 pb-1 whitespace-nowrap [scrollbar-width:thin]">
          {[null, ...categories].map((c) => (
            <button
              key={c ?? ""}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => onCategory(c)}
              className={cn(
                "shrink-0 rounded-full px-3 py-1",
                c === category
                  ? "bg-[#0068ff] font-medium text-white"
                  : "bg-slate-100 text-zinc-700 hover:bg-slate-200",
              )}
            >
              {c ?? "Tất cả"}
            </button>
          ))}
        </div>
      )}

      <ul
        ref={list}
        className="mt-1.5 min-h-0 flex-auto overflow-y-auto border-t border-slate-200"
      >
        {found.map((m, i) => (
          <li key={m.id}>
            <QuickRow
              message={m}
              shortcut={shortcutOf(m, numbers)}
              active={i === active}
              onActive={() => onActive(i)}
              onPick={() => onPick(m)}
            />
          </li>
        ))}
        {found.length === 0 && (
          <li className="px-3 py-10 text-center text-slate-500">
            {total === 0
              ? "Page này chưa có tin nhắn nhanh. Thêm ở Cài đặt › Tin nhắn nhanh."
              : "Không có tin nhắn nhanh nào khớp."}
          </li>
        )}
      </ul>
    </ComposerPanel>
  );
}

function QuickRow({
  message: m,
  shortcut,
  active,
  onActive,
  onPick,
}: {
  message: QuickMessage;
  shortcut: string | null;
  active: boolean;
  onActive: () => void;
  onPick: () => void;
}) {
  const files = [...m.attachments, ...m.children.flatMap((c) => c.attachments)];
  const first = files[0];
  return (
    <button
      // Keeps the focus where it is.
      onMouseDown={(e) => e.preventDefault()}
      onMouseMove={active ? undefined : onActive}
      onClick={onPick}
      title={m.content}
      className={cn(
        "flex h-[43px] w-full items-center gap-2 border-b border-l-2 border-b-slate-200 px-2.5 text-left",
        active ? "border-l-[#0068ff] bg-[#d6e8ff]" : "border-l-transparent",
      )}
    >
      <span className="w-16 shrink-0 truncate text-xs text-slate-500">
        {shortcut ? `/${shortcut}` : ""}
      </span>
      <span
        style={{ backgroundColor: m.background, color: m.color }}
        className="max-w-48 shrink-0 truncate rounded-sm px-1.5 py-0.5 text-[13px] leading-5 font-medium"
      >
        {m.title}
      </span>
      <span className="min-w-0 flex-1 truncate">{m.content}</span>
      {m.children.length > 0 && (
        <span
          title={`${m.children.length} tin nhắn con, gửi ngay sau`}
          className="flex shrink-0 items-center gap-0.5 text-xs text-red-500"
        >
          +{m.children.length}
          <MessageSquareText className="size-3.5" />
        </span>
      )}
      {first && (
        <span
          title={`${files.length} ảnh, file`}
          className="flex shrink-0 items-center gap-1 text-xs text-[#0068ff]"
        >
          {first.type === "image" ? (
            // eslint-disable-next-line @next/next/no-img-element -- our own media
            <img
              src={mediaUrl(first.id)}
              alt=""
              className="size-6 rounded-sm object-cover"
            />
          ) : (
            <FileText className="size-5 text-slate-500" />
          )}
          {files.length}
        </span>
      )}
    </button>
  );
}
