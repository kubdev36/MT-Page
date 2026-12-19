import { MessageSquareText, Pencil, X } from "lucide-react";
import { MAX_REPLY_CHARS } from "@/lib/chat";
import type { Following } from "@/lib/drafts";
import { PickedFiles } from "./PickedFiles";

/**
 * The child messages of the quick message put in, sent right after the reply. Each can be changed or dropped for this
 * send only: the quick message itself stays as it is.
 */
export function FollowingList({
  following,
  editIndex,
  onChange,
  onEdit,
  onDone,
  onRemove,
}: {
  following: Following[];
  /** The child being changed, if any. */
  editIndex: number | null;
  onChange: (index: number, change: Partial<Following>) => void;
  onEdit: (index: number) => void;
  onDone: () => void;
  onRemove: (index: number) => void;
}) {
  return (
    <div className="space-y-1 px-3 pt-2.5 text-xs">
      <p className="text-slate-500">Gửi ngay sau tin này:</p>
      {following.map((f, i) =>
        i === editIndex ? (
          <div key={i} className="space-y-2 rounded border border-slate-300 bg-white p-2">
            <textarea
              autoFocus
              value={f.content}
              maxLength={MAX_REPLY_CHARS}
              rows={3}
              onChange={(e) => onChange(i, { content: e.target.value })}
              onKeyDown={(e) => {
                if (e.key === "Escape") onDone();
              }}
              placeholder="Nội dung tin nhắn con"
              className="w-full resize-y rounded border border-slate-200 px-2 py-1.5 text-sm outline-none focus:border-[#0068ff]"
            />
            {f.files.length > 0 && <PickedFiles picked={f.files} onChange={(files) => onChange(i, { files })} />}
            <div className="flex items-center gap-2">
              <span className="flex-1 text-slate-500">Chỉ đổi cho lần gửi này, tin nhắn nhanh vẫn giữ nguyên.</span>
              <button onClick={onDone} className="rounded bg-[#0068ff] px-3 py-1 font-medium text-white hover:bg-[#0058d6]">
                Xong
              </button>
            </div>
          </div>
        ) : (
          <div key={i} className="flex items-center gap-2 rounded bg-slate-100 py-1 pr-1 pl-2.5">
            <MessageSquareText className="size-3.5 shrink-0 text-slate-500" />
            <span className="min-w-0 flex-1 truncate" title={f.content}>
              {f.content || "(không có chữ)"}
            </span>
            {f.files.length > 0 && <span className="shrink-0 text-slate-500">{f.files.length} ảnh, file</span>}
            <button
              onClick={() => onEdit(i)}
              title="Sửa tin này (chỉ cho lần gửi này)"
              className="shrink-0 rounded p-0.5 text-slate-500 hover:bg-slate-200"
            >
              <Pencil className="size-3.5" />
            </button>
            <button onClick={() => onRemove(i)} title="Bỏ tin này" className="shrink-0 rounded p-0.5 text-slate-500 hover:bg-slate-200">
              <X className="size-3.5" />
            </button>
          </div>
        ),
      )}
    </div>
  );
}
