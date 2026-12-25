import { Reply, Send, X } from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type ConversationDto, convKey, customerLabel, MAX_ATTACHMENTS, type MessageDto, type QuickMessage } from "@/lib/api";
import { appendLine, finishEditing, insertText, MAX_REPLY_CHARS, planSend, quoteOf, slashToken } from "@/lib/chat";
import { draftOf, type Following, publishDrafts, saveDraft } from "@/lib/drafts";
import { addPicked, fromServer, type PickedFile } from "@/lib/files";
import { useMe } from "@/lib/me";
import { pagePlatform } from "@/lib/pages";
import { outOfRules, rulesOf } from "@/lib/send-rules";
import { fillQuick, findQuick, type QuickSearchBy, useQuickGroups, useQuickMessages } from "@/lib/quick";
import { sendReply } from "@/lib/replies";
import { type ComposerPanel, ComposerToolbar } from "./ComposerToolbar";
import { FollowingList } from "./FollowingList";
import { QuotedText } from "./MessageQuote";
import { PickedFiles } from "./PickedFiles";
import { QuickPicker } from "./QuickPicker";
import { StickerPicker } from "./StickerPicker";
import { StorePicker } from "./StorePicker";

/**
 * The reply being written. Enter sends, Shift+Enter adds a line; Enter is ignored while an IME is composing
 * Vietnamese. What is not sent stays as the conversation's draft (see drafts.ts); what a send posts is planSend's.
 */
export function Composer({
  conversation,
  quoting,
  onQuoteDone,
}: {
  conversation: ConversationDto;
  quoting: MessageDto | null;
  onQuoteDone: () => void;
}) {
  const qc = useQueryClient();
  const key = convKey(conversation);
  const [text, setText] = useState(() => draftOf(key).text);
  const [picked, setPicked] = useState<PickedFile[]>(() => draftOf(key).picked);
  const [following, setFollowing] = useState<Following[]>(() => draftOf(key).following);
  // "Ưu tiên gửi" of the quick message put in: the text alone first, then the pictures and files.
  const [textFirst, setTextFirst] = useState(() => draftOf(key).textFirst);
  useEffect(() => saveDraft(key, { text, picked, following, quoting, textFirst }), [key, text, picked, following, quoting, textFirst]);
  // The child message being changed for this send only: the quick message itself stays as it is.
  const [editing, setEditing] = useState<{ key: string; index: number } | null>(null);
  const editIndex = editing?.key === key ? editing.index : null;
  const changeFollowing = (index: number, change: Partial<Following>) =>
    setFollowing(following.map((f, k) => (k === index ? { ...f, ...change } : f)));
  const doneEditing = (next: number | null = null) => {
    const done = finishEditing(following, editIndex, next);
    setFollowing(done.following);
    setEditing(done.editing === null ? null : { key, index: done.editing });
  };
  useEffect(() => publishDrafts, []);
  const [notice, setNotice] = useState<string | null>(null);
  const [panel, setPanel] = useState<ComposerPanel>(null);
  const closePanel = useCallback(() => setPanel(null), []);
  const input = useRef<HTMLTextAreaElement>(null);
  // Not committed yet: no DB id to reply to.
  const provisional = conversation.id < 0;
  const empty = !text.trim() && picked.length === 0 && following.length === 0;
  // What the conversation's platform takes: checked when files are picked, again when sending (a quick message's).
  const platform = pagePlatform(conversation.channelId);
  const rules = rulesOf(platform);

  // Quick messages: "/" then a shortcut typed in the input, or the panel of the toolbar.
  const [quickPage, setQuickPage] = useState(conversation.channelId);
  const [searchBy, setSearchBy] = useState<QuickSearchBy>("all");
  const [category, setCategory] = useState<string | null>(null);
  const { messages: quickMessages, numbers: quickNumbers, autoNumbers } = useQuickMessages(quickPage);
  const me = useMe();
  // Vpage: with the numbers turned off, those without a shortcut are not found by typing.
  const typable = useMemo(() => (autoNumbers ? quickMessages : quickMessages.filter((m) => m.shortcut)), [autoNumbers, quickMessages]);
  const { groups: quickGroups } = useQuickGroups();
  const quickPages = [...new Set(quickGroups.flatMap((g) => g.channels))].sort();
  const categories = [...new Set(quickMessages.flatMap((m) => (m.category ? [m.category] : [])))];
  const [caret, setCaret] = useState(0);
  const [dismissed, setDismissed] = useState<number | null>(null);
  const [search, setSearch] = useState("");
  const slash = useMemo(() => slashToken(text, caret), [text, caret]);
  // The "/shortcut" a pick replaces: also when the agent went on in the search box.
  const token = slash !== null && slash.start !== dismissed ? slash : null;
  const typed = token !== null && panel === null && quickMessages.length > 0;
  const found = useMemo(
    () =>
      typed
        ? findQuick(typable, token.query, searchBy, category, quickNumbers)
        : panel === "quick"
          ? findQuick(quickMessages, search, searchBy, category, quickNumbers)
          : [],
    [typed, token, panel, search, searchBy, category, quickMessages, typable, quickNumbers],
  );
  // A "/" in the middle of a text that matches nothing must not cover the chat.
  const showTyped = typed && found.length > 0;
  // The item chosen with the arrows, for one list: another search starts again at the first.
  const listKey = JSON.stringify([token?.query, search, panel, searchBy, category, quickPage]);
  const [chosen, setChosen] = useState({ listKey, index: 0 });
  const active = chosen.listKey === listKey ? chosen.index : 0;
  const setActive = (index: number) => setChosen({ listKey, index });
  const closeQuick = useCallback(() => {
    setPanel((p) => (p === "quick" ? null : p));
    setDismissed(slash?.start ?? null);
  }, [slash?.start]);

  useEffect(() => {
    const focus = (e: KeyboardEvent) => {
      if (e.key !== "F6") return;
      e.preventDefault(); // the browser would go to its address bar
      input.current?.focus();
    };
    window.addEventListener("keydown", focus);
    return () => window.removeEventListener("keydown", focus);
  }, []);

  useEffect(() => {
    if (quoting) input.current?.focus();
  }, [quoting]);

  const addFiles = (files: File[]) => {
    const added = addPicked(picked, files, rules);
    setPicked(added.picked);
    setNotice(added.notice);
  };
  const send = () => {
    if (provisional) return;
    const all = [...picked, ...following.flatMap((f) => f.files)];
    const refused = outOfRules(
      all.map((f) => ({ type: f.type, name: f.name, size: f.size, mime: f.file?.type })),
      rules,
    );
    if (refused) {
      setNotice(refused);
      return;
    }
    const plan = planSend({ text, picked, following, quoting, textFirst });
    if (plan === null) return;
    if ("error" in plan) {
      setNotice(plan.error);
      return;
    }
    setText("");
    setPicked([]);
    setFollowing([]);
    setEditing(null);
    setTextFirst(false);
    setNotice(null);
    // In order: the replies of a conversation are stored one after another.
    for (const reply of plan) void sendReply(qc, conversation, reply);
    if (quoting) onQuoteDone();
  };
  // Into the input, in place of the "/shortcut" typed or where the caret is: the agent can change it before sending.
  const insertQuick = (m: QuickMessage) => {
    const fill = (s: string) => fillQuick(s, { staff: me?.displayName ?? "Nhân viên", customer: customerLabel(conversation) });
    const from = token ? token.start : (input.current?.selectionStart ?? text.length);
    const to = token ? caret : (input.current?.selectionEnd ?? text.length);
    const inserted = insertText(text, from, to, fill(m.content));
    if (!inserted) {
      setNotice(`Tin dài quá ${MAX_REPLY_CHARS} ký tự, chưa chèn được "${m.title}".`);
      return;
    }
    const files = fromServer(m.attachments, true);
    const room = MAX_ATTACHMENTS - picked.length;
    setText(inserted.text);
    setPicked([...picked, ...files.slice(0, room)]);
    setFollowing([
      ...following,
      ...m.children.map((c) => ({ content: fill(c.content), files: fromServer(c.attachments, true), textFirst: m.textFirst })),
    ]);
    if (files.length > 0) setTextFirst(m.textFirst);
    setNotice(
      files.length > room
        ? `Mỗi lần được tối đa ${MAX_ATTACHMENTS} ảnh và file: ${files.length - room} ảnh, file của "${m.title}" chưa được thêm.`
        : null,
    );
    setPanel(null);
    setSearch("");
    setCaret(inserted.caret);
    requestAnimationFrame(() => {
      input.current?.focus();
      input.current?.setSelectionRange(inserted.caret, inserted.caret);
    });
  };
  // Goes out at once and alone; a text being typed stays.
  const sendSticker = (stickerId: string) => {
    closePanel();
    if (!rules.stickers) return;
    void sendReply(qc, conversation, { stickerId });
    input.current?.focus();
  };
  // Only put into the input: the agent can read and change it before sending.
  const insertStore = (store: string) => {
    closePanel();
    const joined = appendLine(text, store);
    if (joined === null) setNotice(`Tin dài quá ${MAX_REPLY_CHARS} ký tự, chưa chèn được địa chỉ.`);
    else setText(joined);
    input.current?.focus();
  };

  return (
    <div className="relative shrink-0 bg-white">
      {panel === "stickers" && rules.stickers && <StickerPicker onPick={sendSticker} onClose={closePanel} />}
      {panel === "stores" && <StorePicker onPick={insertStore} onClose={closePanel} />}
      {(showTyped || panel === "quick") && (
        <QuickPicker
          found={found}
          total={quickMessages.length}
          numbers={quickNumbers}
          active={active}
          onActive={setActive}
          query={panel === "quick" ? search : (token?.query ?? "")}
          onQuery={(q) => {
            setSearch(q);
            setPanel("quick");
          }}
          by={searchBy}
          onBy={setSearchBy}
          categories={categories}
          category={category}
          onCategory={setCategory}
          pages={quickPages}
          page={quickPage}
          onPage={(p) => {
            setQuickPage(p);
            setCategory(null);
          }}
          onPick={insertQuick}
          onClose={closeQuick}
        />
      )}
      {quoting && (
        <div className="mx-3 mt-2.5 flex items-center gap-2 rounded-r border-l-[3px] border-[#0068ff] bg-slate-100 py-1.5 pr-2 pl-2.5">
          <Reply className="size-4 shrink-0 text-[#0068ff]" />
          <div className="min-w-0 flex-1">
            <QuotedText quoted={quoteOf(quoting).message!} conversation={conversation} />
          </div>
          <button onClick={onQuoteDone} title="Bỏ trích dẫn (Esc)" className="shrink-0 rounded p-1 text-slate-500 hover:bg-slate-200">
            <X className="size-4" />
          </button>
        </div>
      )}
      {picked.length > 0 && (
        <div className="px-3 pt-3">
          <PickedFiles picked={picked} onChange={setPicked} />
          {textFirst && (
            <p className="mt-1.5 flex items-center gap-1.5 text-xs text-slate-500">
              Gửi chữ trước, ảnh và file sau
              <button onClick={() => setTextFirst(false)} title="Gửi ảnh trước, chữ đi kèm ảnh" className="rounded p-0.5 hover:bg-slate-200">
                <X className="size-3" />
              </button>
            </p>
          )}
        </div>
      )}
      {following.length > 0 && (
        <FollowingList
          following={following}
          editIndex={editIndex}
          onChange={changeFollowing}
          onEdit={(i) => doneEditing(i)}
          onDone={() => doneEditing()}
          onRemove={(i) => {
            setEditing(null);
            setFollowing(following.filter((_, k) => k !== i));
          }}
        />
      )}
      {notice && <p className="px-3 pt-2 text-xs text-red-600">{notice}</p>}
      <div className="flex">
        <div className="flex min-w-0 flex-1 gap-3 px-3 py-2.5">
          {platform === "facebook" ? (
            <span
              title="Trả lời qua Messenger"
              className="flex size-8 shrink-0 flex-col items-center justify-center rounded-full border-2 border-[#0866ff] leading-none font-bold text-[#0866ff]"
            >
              <span className="text-[10px]">FB</span>
              <span className="text-[7px]">Page</span>
            </span>
          ) : (
            <span
              title="Trả lời qua Zalo OA"
              className="flex size-8 shrink-0 flex-col items-center justify-center rounded-full border-2 border-[#0068ff] leading-none font-bold text-[#0068ff]"
            >
              <span className="text-[10px]">OA</span>
              <span className="text-[7px]">Zalo</span>
            </span>
          )}
          <textarea
            ref={input}
            value={text}
            onChange={(e) => {
              setText(e.target.value);
              setCaret(e.target.selectionStart);
            }}
            onSelect={(e) => setCaret(e.currentTarget.selectionStart)}
            onPaste={(e) => {
              const files = [...e.clipboardData.files];
              if (files.length === 0) return;
              e.preventDefault();
              addFiles(files);
            }}
            onKeyDown={(e) => {
              if (showTyped && !e.nativeEvent.isComposing) {
                if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                  e.preventDefault();
                  setActive((active + (e.key === "ArrowDown" ? 1 : found.length - 1)) % found.length);
                  return;
                }
                if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") {
                  e.preventDefault();
                  insertQuick(found[Math.min(active, found.length - 1)]);
                  return;
                }
                if (e.key === "Escape") return; // the picker closes, the quote stays
              }
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                send();
              } else if (e.key === "Escape" && !e.nativeEvent.isComposing) onQuoteDone();
            }}
            rows={3}
            maxLength={MAX_REPLY_CHARS}
            disabled={provisional}
            placeholder={
              provisional
                ? "Đang tạo hội thoại…"
                : `Trả lời từ Minh Tuấn Mobile (${conversation.channelId})\n[F6] Nhấn Enter để gửi, Shift + Enter để xuống dòng`
            }
            className="max-h-40 min-h-15 flex-1 resize-none text-sm leading-5 outline-none placeholder:text-slate-500 disabled:bg-white"
          />
        </div>
        <button
          onClick={send}
          disabled={provisional || empty}
          title="Gửi"
          className="flex w-12 shrink-0 items-center justify-center bg-slate-100 text-[#0068ff] hover:bg-slate-200 disabled:text-slate-400 disabled:hover:bg-slate-100"
        >
          <Send className="size-5" />
        </button>
      </div>

      <ComposerToolbar panel={panel} onPanel={setPanel} disabled={provisional} onFiles={addFiles} rules={rules} />
    </div>
  );
}
