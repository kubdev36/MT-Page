import { Check, Search, Settings } from "lucide-react";
import Link from "next/link";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, type ConversationDto, type Label } from "@/lib/api";
import { noteLabels, shortcutText, useLabels } from "@/lib/labels";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";

/** The labels of the open conversation's channel: a click or Alt + key adds one, and once more takes it off. */
export function LabelBar({
  conversation: c,
}: {
  conversation: ConversationDto;
}) {
  const { groups, named, isPending, error } = useLabels();
  const [q, setQ] = useState("");
  const [failed, setFailed] = useState<string | null>(null);
  // The box Ctrl + Alt opens, for a code of several characters.
  const [code, setCode] = useState<string | null>(null);
  const codeInput = useRef<HTMLInputElement>(null);
  const usable = useMemo(
    () =>
      groups
        .find((g) => g.channels.includes(c.channelId))
        ?.labels.filter((l) => l.enabled) ?? [],
    [groups, c.channelId],
  );
  const needle = fold(q.trim());
  // Also those it has but that are switched off, or of another group: they can still be taken off.
  const others = named(c.labelIds).filter((l) => !usable.includes(l));
  const shown = [...usable, ...others].filter((l) =>
    fold(l.name).includes(needle),
  );
  // A conversation is not in the database yet for a moment after its first message.
  const stored = c.id > 0;

  // A second press while the first is on its way would take back what the agent has not seen yet.
  const busy = useRef(new Set<number>());
  const toggle = useCallback(
    async (label: Label) => {
      if (!stored || busy.current.has(label.id)) return;
      const on = !c.labelIds.includes(label.id);
      busy.current.add(label.id);
      setFailed(null);
      try {
        noteLabels(await api.setLabel(c.id, label.id, on));
      } catch {
        setFailed(
          `Chưa ${on ? "gắn" : "gỡ"} được nhãn "${label.name}". Hãy thử lại.`,
        );
      } finally {
        busy.current.delete(label.id);
      }
    },
    [c.id, c.labelIds, stored],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Ctrl + Alt alone, pressed in either order (AltGr reports "AltGraph", and is left alone).
      if (
        !e.repeat &&
        !e.metaKey &&
        !e.shiftKey &&
        ((e.key === "Control" && e.altKey) || (e.key === "Alt" && e.ctrlKey))
      ) {
        if (usable.some((l) => l.shortcut && l.shortcut.length > 1)) {
          e.preventDefault();
          setCode("");
        }
        return;
      }
      // Ctrl + Alt is AltGr, which types characters.
      if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || e.repeat) return;
      // Option on a Mac types another character: then the key itself tells.
      const key = /^[a-z0-9]$/i.test(e.key)
        ? e.key.toUpperCase()
        : /^(?:Key|Digit)(.)$/.exec(e.code)?.[1];
      const label = key && usable.find((l) => l.shortcut === key);
      if (!label) return;
      e.preventDefault();
      void toggle(label);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [usable, toggle]);
  useEffect(() => {
    if (code !== null) codeInput.current?.focus();
  }, [code]);
  const applyCode = () => {
    const typed = (code ?? "").trim().toUpperCase();
    setCode(null);
    if (!typed) return;
    const label = usable.find((l) => l.shortcut === typed);
    if (label) void toggle(label);
    else setFailed(`Không có nhãn nào có mã "${typed}".`);
  };

  return (
    <div className="shrink-0 bg-slate-100">
      <div className="flex items-center gap-3 px-3 py-1.5 text-xs text-slate-600">
        <span className="min-w-0 flex-1 text-red-600">{failed}</span>
        {code !== null && (
          <input
            ref={codeInput}
            value={code}
            maxLength={10}
            onChange={(e) =>
              setCode(e.target.value.toUpperCase().replace(/[^0-9A-Z]/g, ""))
            }
            onKeyDown={(e) => {
              if (e.key === "Escape") setCode(null);
              else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                e.preventDefault();
                applyCode();
              }
            }}
            onBlur={() => setCode(null)}
            placeholder="Gõ mã nhãn, Enter"
            title="Mã phím tắt của nhãn, Enter để gắn hoặc gỡ, Esc để thôi"
            className="h-6 w-32 shrink-0 rounded border border-[#3b6fcf] bg-white px-1.5 font-mono uppercase outline-none placeholder:font-sans placeholder:normal-case placeholder:text-slate-400"
          />
        )}
        {usable.length > 0 && (
          <label className="flex h-6 w-36 shrink-0 items-center gap-1 rounded border border-slate-300 bg-white px-1.5 focus-within:border-[#3b6fcf]">
            <Search className="size-3 shrink-0 text-slate-400" />
            <input
              value={q}
              onChange={(e) => setQ(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setQ("");
                else if (
                  e.key === "Enter" &&
                  !e.nativeEvent.isComposing &&
                  needle &&
                  shown[0]
                ) {
                  void toggle(shown[0]);
                  setQ("");
                }
              }}
              placeholder="Tìm nhãn"
              title="Enter để gắn nhãn đầu tiên tìm thấy"
              className="w-full bg-transparent outline-none placeholder:text-slate-400"
            />
          </label>
        )}
        <span
          title="Giữ Alt (Option trên macOS) và bấm phím tắt một ký tự của nhãn. Mã nhiều ký tự: bấm Ctrl + Alt, gõ mã rồi Enter."
          className="shrink-0 rounded border border-slate-300 bg-white px-1.5 py-0.5 text-[11px] leading-none text-slate-500"
        >
          Alt + phím
        </span>
        <Link
          href="/settings/labels"
          title="Cài đặt nhãn"
          className="shrink-0 text-slate-700 hover:text-[#3b6fcf]"
        >
          <Settings className="size-4" />
        </Link>
      </div>
      {/* Each row fills the whole width, except the last one: the empty item takes its free space. */}
      <div className="flex max-h-28 flex-wrap overflow-y-auto bg-white">
        {shown.map((l) => {
          const on = c.labelIds.includes(l.id);
          return (
            <button
              key={l.id}
              onClick={() => toggle(l)}
              disabled={!stored}
              aria-pressed={on}
              title={`${on ? "Bấm để gỡ" : "Bấm để gắn"}${l.shortcut ? ` · ${shortcutText(l.shortcut)}` : ""}`}
              style={{ backgroundColor: l.background, color: l.color }}
              className={cn(
                "flex grow items-center justify-center gap-1 px-1.5 py-0.5 text-xs font-medium whitespace-nowrap",
                on ? "font-bold" : "opacity-45 hover:opacity-100",
              )}
            >
              {on && <Check className="size-3" strokeWidth={3.5} />}
              {l.name}
            </button>
          );
        })}
        <span className="grow-[9999]" />
        {needle && shown.length === 0 && (
          <p className="w-full px-3 py-1 text-xs text-slate-500">
            Không có nhãn này
          </p>
        )}
        {!isPending && usable.length === 0 && !needle && (
          <p className="w-full px-3 py-1 text-xs text-slate-500">
            {error ? (
              "Chưa tải được nhãn"
            ) : (
              <>
                Kênh này chưa có nhãn.{" "}
                <Link
                  href="/settings/labels"
                  className="font-medium text-[#3b6fcf] hover:underline"
                >
                  Cài đặt nhãn
                </Link>
              </>
            )}
          </p>
        )}
      </div>
    </div>
  );
}
