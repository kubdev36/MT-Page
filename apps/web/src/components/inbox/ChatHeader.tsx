import { useQueryClient } from "@tanstack/react-query";
import { Check, CircleMinus, Ellipsis, Link, Loader2, Mail, Pencil, RefreshCw, Reply, RotateCw, Search, Sparkles, X } from "lucide-react";
import { useState } from "react";
import { type ConversationDto, customerLabel } from "@/lib/api";
import { MAX_CUSTOMER_NAME, saveCustomer, saveProblem } from "@/lib/customer";
import { channelLabel } from "@/lib/format";
import { useCan } from "@/lib/me";
import { Avatar } from "./Avatar";

/**
 * The customer and the page of the open conversation. The pencil names the customer (Thông tin khách hàng); the
 * other buttons are only drawn: out of the POC's scope.
 */
export function ChatHeader({ conversation }: { conversation: ConversationDto }) {
  const qc = useQueryClient();
  // Not stored yet: no customer to name.
  const canEdit = useCan("customer.edit") && conversation.id > 0;
  const [name, setName] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  const cancel = () => {
    setName(null);
    setProblem(null);
  };
  const save = async () => {
    if (name === null || saving) return;
    setSaving(true);
    setProblem(null);
    try {
      // Empty: back to the customer's id on the channel.
      await saveCustomer(qc, conversation, { name: name.trim() || null });
      setName(null);
    } catch (e) {
      setProblem(saveProblem(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <header className="flex h-14 shrink-0 items-center gap-3 border-b border-slate-300 bg-slate-100 px-3">
      <Avatar id={conversation.externalCustomerId} size={40} badge={false} />
      <div className="min-w-0 flex-1">
        {name === null ? (
          <div className="flex items-center gap-2">
            <span className="truncate text-[15px] font-semibold">{customerLabel(conversation)}</span>
            <RefreshCw className="size-3.5 shrink-0 text-[#3b6fcf]" />
            {canEdit && (
              <button
                type="button"
                title="Sửa tên khách hàng"
                onClick={() => setName(conversation.customerName ?? "")}
                className="shrink-0 rounded p-0.5 text-[#3b6fcf] hover:bg-blue-50"
              >
                <Pencil className="size-3.5" />
              </button>
            )}
          </div>
        ) : (
          <div className="flex items-center gap-1">
            <input
              autoFocus
              aria-label="Tên khách hàng"
              placeholder={conversation.externalCustomerId}
              maxLength={MAX_CUSTOMER_NAME}
              value={name}
              readOnly={saving}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => {
                if (e.nativeEvent.isComposing) return;
                if (e.key === "Enter") void save();
                else if (e.key === "Escape") cancel();
              }}
              className="h-6 w-64 rounded border border-[#1677ff] bg-white px-2 text-[15px] font-semibold outline-none"
            />
            <button type="button" title="Lưu" onClick={() => void save()} className="rounded p-1 text-emerald-600 hover:bg-emerald-50">
              {saving ? <Loader2 className="size-4 animate-spin" /> : <Check className="size-4" />}
            </button>
            <button type="button" title="Hủy" onClick={cancel} className="rounded p-1 text-slate-500 hover:bg-slate-200">
              <X className="size-4" />
            </button>
          </div>
        )}
        <div className={problem ? "truncate text-xs text-red-600" : "truncate text-xs text-slate-500"}>
          {problem ?? (
            <>
              {channelLabel(conversation.channelId)}
              {conversation.customerPhone && ` · ${conversation.customerPhone}`}
            </>
          )}
        </div>
        <div className="mt-0.5 flex gap-2 text-[#3b6fcf]">
          <Link className="size-3" />
        </div>
      </div>
      <div className="flex items-center gap-1 text-[#3b6fcf]">
        {[Search, RotateCw, CircleMinus, Sparkles, Mail, Reply, Ellipsis].map((Icon, i) => (
          <button key={i} disabled title="Ngoài phạm vi POC" className="rounded p-2 hover:bg-blue-50">
            <Icon className="size-5" />
          </button>
        ))}
      </div>
    </header>
  );
}
