"use client";

import { AlertCircle, Eye, EyeOff, Loader2 } from "lucide-react";
import { useState } from "react";
import { api, HttpError } from "@/lib/api";
import { nextPath } from "@/lib/next-path";
import { cn } from "@/lib/utils";

export default function LoginPage() {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [shown, setShown] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [capsLock, setCapsLock] = useState(false);
  const [forgot, setForgot] = useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (busy) return;
    setBusy(true);
    setFailed(null);
    try {
      await api.login(username, password);
      // A full load: everything cached was for nobody.
      window.location.assign(
        nextPath(window.location.search, window.location.origin),
      );
    } catch (err) {
      const status = err instanceof HttpError ? err.status : 0;
      setFailed(
        status === 0
          ? "Không kết nối được máy chủ. Hãy thử lại."
          : status >= 500
            ? "Máy chủ đang bận. Hãy thử lại."
            : (err as Error).message,
      );
      setPassword("");
      setBusy(false);
    }
  };

  const watchCapsLock = (e: React.KeyboardEvent) =>
    setCapsLock(e.getModifierState("CapsLock"));

  return (
    <main className="flex min-h-screen items-center justify-center bg-slate-100 p-4">
      <div className="w-full max-w-[400px] rounded-xl bg-white p-8 shadow-sm ring-1 ring-slate-200">
        {/* eslint-disable-next-line @next/next/no-img-element -- our own file */}
        <img
          src="/img/logo.png"
          alt="Minh Tuấn Mobile"
          className="mx-auto h-16 w-auto"
        />
        <h1 className="mt-6 text-center text-xl font-semibold text-slate-900">
          Đăng nhập
        </h1>

        <form onSubmit={submit} className="mt-6">
          {failed && (
            <div
              role="alert"
              className="mb-5 flex items-start gap-2 rounded-lg border border-red-200 bg-red-50 px-3 py-2.5 text-red-700"
            >
              <AlertCircle className="mt-0.5 size-4 shrink-0" />
              <span>{failed}</span>
            </div>
          )}

          <label htmlFor="username" className={labelClass}>
            Tên đăng nhập
          </label>
          <input
            id="username"
            autoFocus
            required
            autoComplete="username"
            autoCapitalize="none"
            spellCheck={false}
            value={username}
            maxLength={50}
            onChange={(e) => setUsername(e.target.value)}
            className={inputClass}
          />

          <label htmlFor="password" className={cn(labelClass, "mt-4")}>
            Mật khẩu
          </label>
          <div className="relative flex items-center">
            <input
              id="password"
              required
              type={shown ? "text" : "password"}
              autoComplete="current-password"
              value={password}
              maxLength={128}
              aria-describedby={capsLock ? "caps-lock" : undefined}
              onChange={(e) => setPassword(e.target.value)}
              onKeyDown={watchCapsLock}
              onKeyUp={watchCapsLock}
              onBlur={() => setCapsLock(false)}
              className={cn(inputClass, "pr-10")}
            />
            <button
              type="button"
              onClick={() => setShown(!shown)}
              aria-label={shown ? "Ẩn mật khẩu" : "Hiện mật khẩu"}
              title={shown ? "Ẩn mật khẩu" : "Hiện mật khẩu"}
              className="absolute right-1.5 flex size-7 items-center justify-center rounded text-slate-400 hover:text-slate-700"
            >
              {shown ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
            </button>
          </div>
          <div className="mt-1.5 flex items-start justify-between gap-3">
            <span id="caps-lock" className="text-xs text-amber-600">
              {capsLock && "Caps Lock đang bật."}
            </span>
            <button
              type="button"
              onClick={() => setForgot(!forgot)}
              aria-expanded={forgot}
              className="shrink-0 text-[13px] text-red-600 hover:underline"
            >
              Quên mật khẩu?
            </button>
          </div>
          {forgot && (
            <p className="mt-2 rounded-lg bg-slate-50 px-3 py-2.5 text-[13px] text-slate-600">
              Hãy liên hệ quản lý để được đặt lại mật khẩu, kể cả khi tài khoản
              bị khóa.
            </p>
          )}

          <button
            type="submit"
            disabled={busy}
            className="mt-6 flex h-10 w-full items-center justify-center gap-2 rounded-lg bg-red-600 font-medium text-white hover:bg-red-700 disabled:cursor-wait disabled:opacity-70"
          >
            {busy && <Loader2 className="size-4 animate-spin" />}
            {busy ? "Đang đăng nhập…" : "Đăng nhập"}
          </button>
        </form>
      </div>
    </main>
  );
}

const labelClass = "mb-1.5 block text-slate-600";

const inputClass =
  "h-10 w-full rounded-lg border border-slate-300 px-3 outline-none focus:border-red-500 focus:ring-2 focus:ring-red-500/15";
