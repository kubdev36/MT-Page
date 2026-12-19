import { CircleMinus, Ellipsis, Link, Mail, Pencil, RefreshCw, Reply, RotateCw, Search, Sparkles } from "lucide-react";
import type { ConversationDto } from "@/lib/api";
import { channelLabel } from "@/lib/format";
import { Avatar } from "./Avatar";

/** The customer and the page of the open conversation. Its buttons are only drawn: out of the POC's scope. */
export function ChatHeader({ conversation }: { conversation: ConversationDto }) {
  return (
    <header className="flex h-14 shrink-0 items-center gap-3 border-b border-slate-300 bg-slate-100 px-3">
      <Avatar id={conversation.externalCustomerId} size={40} badge={false} />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span className="truncate text-[15px] font-semibold">{conversation.externalCustomerId}</span>
          <RefreshCw className="size-3.5 text-[#3b6fcf]" />
          <Pencil className="size-3.5 text-[#3b6fcf]" />
        </div>
        <div className="truncate text-xs text-slate-500">{channelLabel(conversation.channelId)}</div>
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
