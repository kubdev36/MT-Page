"use client";

import { useQuery } from "@tanstack/react-query";
import { TopNav } from "@/components/inbox/TopNav";
import { AssignmentReport } from "@/components/reports/AssignmentReport";
import { alertNewMessage } from "@/lib/alerts";
import { api } from "@/lib/api";
import { qk, useRealtime } from "@/lib/realtime";

/** Báo cáo > Nhân viên > Lịch sử nhận / chuyển hội thoại. */
export default function AssignmentReportPage() {
  const { status, lastEventAt } = useRealtime(alertNewMessage);
  const unread = useQuery({ queryKey: qk.unreadCount, queryFn: api.unreadCount });
  return (
    <div className="flex h-screen flex-col text-zinc-900">
      <TopNav page="/reports" unread={unread.data?.count ?? 0} status={status} lastEventAt={lastEventAt} />
      <main className="min-h-0 flex-1 overflow-y-auto bg-[#eef0f3]">
        <AssignmentReport />
      </main>
    </div>
  );
}
