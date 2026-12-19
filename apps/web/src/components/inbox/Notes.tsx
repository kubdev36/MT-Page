import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Loader2, Palette, Paperclip, Save, Trash2 } from "lucide-react";
import { useRef, useState } from "react";
import { Menu } from "@/components/settings/Menu";
import { api, type ConversationDto, type NoteDto } from "@/lib/api";
import { addPicked, PICKABLE } from "@/lib/files";
import { shortDateTime } from "@/lib/format";
import { editNote, hasContent, saveNote, useNoteDraft } from "@/lib/notes";
import { qk } from "@/lib/realtime";
import { cn } from "@/lib/utils";
import { LinkedText } from "./LinkedText";
import { PickedFiles } from "./PickedFiles";
import { Tile } from "./SharedMedia";
import { useCan } from "@/lib/me";

/** Same limit as the API (domain::MAX_REPLY_CHARS). */
const MAX_CHARS = 2000;
/** Shown before "Xem thêm". */
const SHORT = 3;
/** Light, so that the text stays readable. */
const COLORS: [string | null, string][] = [
  [null, "Không màu"],
  ["#fef3c7", "Vàng"],
  ["#ffedd5", "Cam"],
  ["#fee2e2", "Đỏ"],
  ["#fce7f3", "Hồng"],
  ["#ede9fe", "Tím"],
  ["#dbeafe", "Xanh dương"],
  ["#dcfce7", "Xanh lá"],
];

/** Internal: the customer never gets them. */
export function Notes({ conversation: c }: { conversation: ConversationDto }) {
  const qc = useQueryClient();
  const draft = useNoteDraft(c);
  const input = useRef<HTMLTextAreaElement>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const canWrite = useCan("conversation.notes");
  // Not stored yet: nothing to attach a note to.
  const locked = c.id < 0 || draft.saving;
  const addFiles = (files: File[]) => {
    const { picked, notice } = addPicked(draft.picked, files);
    editNote(c, { picked, problem: notice });
    input.current?.focus(); // Enter saves
  };
  const save = () => void saveNote(qc, c);
  // Phân quyền: without it the notes are only read.
  if (!canWrite) return null;

  return (
    <div className="border-b border-slate-200 p-2.5">
      <div className="flex gap-1.5">
        <div className="relative flex-1">
          <textarea
            ref={input}
            value={draft.text}
            onChange={(e) => editNote(c, { text: e.target.value })}
            onKeyDown={(e) => {
              if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing) return;
              e.preventDefault();
              save();
            }}
            onPaste={(e) => {
              const files = [...e.clipboardData.files];
              if (files.length === 0 || locked) return;
              e.preventDefault();
              addFiles(files);
            }}
            // Not `disabled`: it would lose the focus on every save.
            readOnly={locked}
            maxLength={MAX_CHARS}
            aria-label="Ghi chú"
            placeholder="Nhập ghi chú, Shift+Enter để xuống dòng, Enter để lưu"
            style={{ background: draft.color ?? undefined }}
            className="block h-21 min-h-21 w-full resize-y rounded border border-slate-300 py-2 pr-11 pl-3.5 text-sm leading-[22px] outline-none placeholder:text-slate-500 focus:border-[#1677ff]"
          />
          <div className="absolute top-1.5 right-1">
            <Menu
              button={<Palette className="size-4" />}
              title="Chọn màu ghi chú"
              className="flex size-6 items-center justify-center rounded text-[#1677ff] hover:bg-blue-50"
              panelClassName="right-0 grid w-36 grid-cols-4 gap-2 px-2.5 py-2.5"
            >
              {(close) =>
                COLORS.map(([color, name]) => (
                  <button
                    key={name}
                    type="button"
                    title={name}
                    disabled={locked}
                    onClick={() => {
                      editNote(c, { color });
                      close();
                      input.current?.focus();
                    }}
                    style={{ background: color ?? "#ffffff" }}
                    className={cn(
                      "size-6 rounded-full border",
                      color === draft.color ? "border-[#1677ff] ring-2 ring-[#1677ff]/40" : "border-slate-300 hover:border-slate-500",
                    )}
                  />
                ))
              }
            </Menu>
          </div>
        </div>
        <div className="space-y-1.5">
          <button onClick={save} disabled={locked || !hasContent(draft)} title="Lưu ghi chú (Enter)" className={SIDE}>
            {draft.saving ? <Loader2 className="size-4 animate-spin" /> : <Save className="size-4" />}
          </button>
          <button
            onClick={() => fileInput.current?.click()}
            disabled={locked}
            title="Đính kèm ảnh, hoặc file PDF, DOC, DOCX, CSV"
            className={SIDE}
          >
            <Paperclip className="size-4" />
          </button>
          <input
            ref={fileInput}
            type="file"
            accept={PICKABLE}
            multiple
            hidden
            onChange={(e) => {
              addFiles([...(e.target.files ?? [])]);
              e.target.value = ""; // picking the same file again must fire onChange
            }}
          />
        </div>
      </div>
      {draft.picked.length > 0 && (
        <fieldset disabled={locked} className="pt-2.5">
          <PickedFiles picked={draft.picked} onChange={(picked) => editNote(c, { picked })} />
        </fieldset>
      )}
      {draft.problem && <p className="pt-2 text-xs text-red-600">{draft.problem}</p>}
      <SavedNotes conversationId={c.id} />
    </div>
  );
}

const SIDE =
  "flex size-7.5 items-center justify-center rounded bg-slate-100 text-[#1677ff] enabled:hover:bg-blue-100 disabled:bg-slate-50 disabled:text-[#1677ff]/50";

function SavedNotes({ conversationId }: { conversationId: number }) {
  const [all, setAll] = useState(false);
  const { data, error } = useQuery({
    queryKey: qk.notes(conversationId),
    queryFn: () => api.notes(conversationId),
    enabled: conversationId > 0,
  });
  const notes = data?.items ?? [];
  return (
    <>
      {error && <p className="pt-2 text-xs text-red-600">Chưa tải được các ghi chú đã lưu.</p>}
      {notes.length > 0 && (
        <ul className="space-y-2 pt-2.5">
          {(all ? notes : notes.slice(0, SHORT)).map((n) => (
            <Note key={n.id} note={n} conversationId={conversationId} />
          ))}
        </ul>
      )}
      {notes.length > SHORT && (
        <button onClick={() => setAll(!all)} className="pt-2 text-xs text-[#1677ff] hover:underline">
          {all ? "Thu gọn" : `Xem thêm ${notes.length - SHORT} ghi chú`}
        </button>
      )}
    </>
  );
}

function Note({ note: n, conversationId }: { note: NoteDto; conversationId: number }) {
  const qc = useQueryClient();
  const canWrite = useCan("conversation.notes");
  const [removing, setRemoving] = useState<"ask" | "busy" | "failed" | null>(null);
  const remove = async () => {
    setRemoving("busy");
    try {
      await api.deleteNote(conversationId, n.id);
      await qc.invalidateQueries({ queryKey: qk.notes(conversationId) });
    } catch {
      setRemoving("failed");
    }
  };
  return (
    <li style={{ background: n.color ?? "#ffffff" }} className="group/note rounded border border-slate-200 px-3 py-2 text-sm">
      {n.content && (
        <p className="leading-5 break-words whitespace-pre-wrap">
          <LinkedText text={n.content} />
        </p>
      )}
      {n.attachments.length > 0 && (
        <div className="flex flex-wrap gap-2 py-1.5">
          {n.attachments.map((attachment) => (
            <Tile key={attachment.id} shared={{ key: attachment.id, sentAt: n.createdAt, item: { type: "attachment", attachment } }} />
          ))}
        </div>
      )}
      <div className="mt-1 flex h-5 items-center justify-between text-xs text-slate-500">
        <span>
          {n.actor === "agent" ? "Nhân viên" : n.actor} · {shortDateTime(n.createdAt)}
        </span>
        {!canWrite ? null : removing === null ? (
          <button
            onClick={() => setRemoving("ask")}
            title="Xóa ghi chú"
            className="opacity-0 group-hover/note:opacity-100 hover:text-red-600 focus-visible:opacity-100"
          >
            <Trash2 className="size-3.5" />
          </button>
        ) : (
          <span className="flex gap-2.5">
            {removing === "failed" ? "Chưa xóa được." : "Xóa ghi chú này?"}
            <button onClick={remove} disabled={removing === "busy"} className="font-medium text-red-600 hover:underline disabled:opacity-50">
              Xóa
            </button>
            <button onClick={() => setRemoving(null)} disabled={removing === "busy"} className="hover:underline">
              Không
            </button>
          </span>
        )}
      </div>
    </li>
  );
}
