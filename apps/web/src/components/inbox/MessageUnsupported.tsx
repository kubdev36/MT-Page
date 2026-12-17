import { MessageCircleQuestion } from "lucide-react";
import { clockTime } from "@/lib/format";

/** Something we cannot show. The agent must still know that the customer wrote. */
export function MessageUnsupported({ sentAt }: { sentAt: string }) {
  return (
    <div className="flex w-72 max-w-full gap-3 rounded-xl border border-dashed border-slate-300 bg-white px-3.5 py-3 shadow-sm">
      <MessageCircleQuestion className="mt-0.5 size-5 shrink-0 text-slate-500" />
      <div className="min-w-0 flex-1">
        <p className="text-[15px] leading-5 font-semibold text-slate-900">Tin chưa hỗ trợ</p>
        <p className="mt-1 text-[13px] leading-[1.45] text-slate-600">Khách gửi một loại tin chưa xem được ở đây. Mở Zalo để xem.</p>
        <p className="mt-1 text-right text-xs text-slate-400">{clockTime(sentAt)}</p>
      </div>
    </div>
  );
}
