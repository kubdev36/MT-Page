"use client";

import { useQueryClient } from "@tanstack/react-query";
import { CheckCircle2, Loader2, XCircle } from "lucide-react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";
import { SettingsShell } from "@/components/settings/SettingsShell";
import { api, HttpError } from "@/lib/api";
import { consentAnswer } from "@/lib/connections";
import { explain } from "@/lib/errors";
import { choosePagesUrl } from "@/lib/pages";
import { qk } from "@/lib/realtime";

type Outcome = { kind: "busy" } | { kind: "done"; id: string; name: string } | { kind: "failed"; message: string };

/** A code is changed once: React may run the effect twice, a second change would be refused. */
const finishing = new Map<string, ReturnType<typeof api.zaloConnectFinish>>();
/** The call of the last answer read, for the second run, which finds the address cleaned. */
const LAST = "\u0000last";

/**
 * Where Zalo's consent page sends the browser back to (the Callback URL of the Zalo app): `?code=&oa_id=&state=`.
 * The code goes to the API, which stores the page's token; then the address bar loses the code.
 */
export default function ZaloConnected() {
  const qc = useQueryClient();
  const router = useRouter();
  const [outcome, setOutcome] = useState<Outcome>({ kind: "busy" });

  useEffect(() => {
    const search = window.location.search;
    window.history.replaceState(null, "", window.location.pathname);
    // Run again (React's second run, the address already cleaned): the first call's answer.
    let call = finishing.get(search) ?? (search === "" ? finishing.get(LAST) : undefined);
    if (!call && search === "") {
      // Reloaded after the answer was read (the address is cleaned at once), or opened by hand: nothing to finish
      // here, and "Zalo sent no code" would be wrong after a page was connected. The list tells how it went.
      router.replace("/settings/pages");
      return;
    }
    if (!call) {
      const answer = consentAnswer(search);
      call =
        answer.kind === "code"
          ? api.zaloConnectFinish({ state: answer.state, code: answer.code, oaId: answer.oaId })
          : Promise.reject(
              new Error(
                answer.kind === "refused" ? "Bạn chưa cho phép MTMPage trên Zalo, nên page chưa được kết nối." : "Zalo không gửi mã cấp quyền về.",
              ),
            );
      finishing.set(search, call);
      finishing.set(LAST, call);
    }
    let live = true;
    call.then(
      (page) => {
        qc.invalidateQueries({ queryKey: qk.connections });
        qc.invalidateQueries({ queryKey: qk.pages });
        if (live) setOutcome({ kind: "done", ...page });
      },
      (e) =>
        live &&
        setOutcome({
          kind: "failed",
          message: e instanceof HttpError ? explain(e, "Chưa kết nối được page. Hãy thử lại.") : (e as Error).message,
        }),
    );
    return () => {
      live = false;
    };
  }, [qc, router]);

  return (
    <SettingsShell page="/settings/pages" title="Kết nối Zalo OA">
      <div className="max-w-xl rounded-md bg-white p-6 text-sm">
        {outcome.kind === "busy" ? (
          <p className="flex items-center gap-2 text-slate-600">
            <Loader2 className="size-5 animate-spin" />
            Đang kết nối page với Zalo...
          </p>
        ) : outcome.kind === "done" ? (
          <div className="space-y-4">
            <p className="flex items-center gap-2 text-base font-medium text-emerald-700">
              <CheckCircle2 className="size-5" />
              Đã kết nối {outcome.name || outcome.id}.
            </p>
            <p className="text-slate-600">
              Hãy chọn page này để làm việc với nó trong hộp thư, và giao page cho nhân viên ở Cài đặt › Nhân viên.
            </p>
            <div className="flex gap-2">
              <a href={choosePagesUrl("/settings/pages")} className="rounded-md bg-[#3b6fcf] px-4 py-2 font-medium text-white hover:bg-[#2f5db3]">
                Chọn pages làm việc
              </a>
              <Link href="/settings/pages" className="rounded-md border border-slate-300 px-4 py-2 hover:bg-slate-50">
                Về Danh sách pages
              </Link>
            </div>
          </div>
        ) : (
          <div className="space-y-4">
            <p role="alert" className="flex items-start gap-2 text-red-700">
              <XCircle className="mt-0.5 size-5 shrink-0" />
              {outcome.message}
            </p>
            <Link href="/settings/pages" className="inline-block rounded-md border border-slate-300 px-4 py-2 hover:bg-slate-50">
              Về Danh sách pages
            </Link>
          </div>
        )}
      </div>
    </SettingsShell>
  );
}
