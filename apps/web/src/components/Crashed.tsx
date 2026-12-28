"use client";

import { AlertCircle } from "lucide-react";
import { useEffect } from "react";

/**
 * What shows instead of a screen that failed while drawing (app/error.tsx, app/global-error.tsx): a sentence the agent
 * can act on, not a blank page or the framework's own English one. Typed text is kept (lib/drafts), so reloading costs
 * nothing but the pictures picked and not sent yet.
 */
export function Crashed({ error, retry }: { error: unknown; retry: () => void }) {
  useEffect(() => {
    console.error(error);
  }, [error]);
  const digest = error instanceof Error && "digest" in error ? String(error.digest) : null;
  return (
    <main className="flex min-h-screen items-center justify-center bg-slate-100 p-4">
      <div className="w-full max-w-[440px] rounded-xl bg-white p-8 text-center shadow-sm ring-1 ring-slate-200">
        <AlertCircle className="mx-auto size-10 text-red-500" />
        <h1 className="mt-4 text-lg font-semibold text-slate-900">Màn hình này gặp lỗi</h1>
        <p className="mt-2 text-slate-600">
          Tin nhắn và bản nháp đang gõ vẫn còn. Bấm &quot;Thử lại&quot;; nếu vẫn lỗi, tải lại trang. Lỗi lặp lại thì báo
          quản trị viên, kèm giờ xảy ra.
        </p>
        {digest && <p className="mt-2 text-xs text-slate-400">Mã lỗi: {digest}</p>}
        <div className="mt-6 flex justify-center gap-3">
          <button
            type="button"
            onClick={() => retry()}
            className="rounded-md bg-[#3b6fcf] px-5 py-2 font-medium text-white hover:bg-[#2f5db3]"
          >
            Thử lại
          </button>
          <button
            type="button"
            onClick={() => window.location.reload()}
            className="rounded-md px-5 py-2 font-medium text-slate-700 ring-1 ring-slate-300 hover:bg-slate-50"
          >
            Tải lại trang
          </button>
        </div>
      </div>
    </main>
  );
}
