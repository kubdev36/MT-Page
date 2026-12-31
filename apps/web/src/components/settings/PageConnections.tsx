"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ChevronDown, Loader2, Plus, RefreshCw, Settings, Unplug } from "lucide-react";
import { useState } from "react";
import { PlatformBadge } from "@/components/PlatformBadge";
import { api, HttpError } from "@/lib/api";
import {
  canDisconnect,
  canReconnect,
  CONNECTABLE,
  type ConnectionDto,
  inTab,
  needingCare,
  statusOf,
  type Tab,
  TABS,
  type Tone,
  when,
} from "@/lib/connections";
import { explain } from "@/lib/errors";
import { useMe } from "@/lib/me";
import { avatarColor, initials } from "@/lib/format";
import type { Platform } from "@/lib/pages";
import { qk } from "@/lib/realtime";
import { cn } from "@/lib/utils";
import { Dialog } from "./Dialog";
import { Menu, MenuItem } from "./Menu";

const retry = (n: number, e: unknown) => !(e instanceof HttpError && e.status >= 400 && e.status < 500) && n < 2;

/** The color of a status, as Vpage colors a date: green still good, orange soon due, red over. */
const TONE: Record<Tone, string> = {
  ok: "text-emerald-600",
  warn: "text-orange-500",
  bad: "text-red-600",
  off: "text-slate-500",
};

/**
 * Cài đặt > Danh sách pages (ADR-030), directors only, laid out as Vpage's Hạn sử dụng: the platforms on the left,
 * tabs by state, one row per page with its state on the right and its actions under the gear. Thêm kết nối (a Zalo
 * OA, through Zalo's consent page), Kết nối lại when Zalo no longer takes the page's token, Ngắt kết nối.
 */
const useConnections = (enabled = true) =>
  useQuery({
    queryKey: qk.connections,
    queryFn: api.connections,
    retry,
    enabled,
    // Not asked again once refused (not a director): it would be refused every minute.
    refetchInterval: (q) => (q.state.error instanceof HttpError && q.state.error.status === 403 ? false : 60_000),
  });

/** If the browser stays on this page after all (the director answered "Stay" to a leave warning), the button works again. */
const STILL_HERE_MS = 4_000;

/** To Zalo's consent page; it comes back to /settings/pages/zalo. `channel`: connecting that page again. */
function useZaloConnect() {
  const [going, setGoing] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const connect = async (channel?: string) => {
    setGoing(channel ?? "new");
    setFailed(null);
    try {
      const { url } = await api.zaloConnectStart(channel);
      window.location.assign(url);
      window.setTimeout(() => setGoing(null), STILL_HERE_MS);
    } catch (e) {
      setFailed(explain(e, "Chưa mở được trang cấp quyền của Zalo. Hãy thử lại."));
      setGoing(null);
    }
  };
  return { going, failed, connect };
}

/** "Thêm kết nối Zalo OA", beside the title (SettingsShell `actions`); directors only, not shown to others. */
export function ConnectZalo() {
  const director = useMe()?.role === "director";
  const list = useConnections(director);
  const { going, failed, connect } = useZaloConnect();
  if (!director) return null;
  const ready = list.data?.zalo.canConnect ?? false;
  return (
    <>
      {failed && (
        <span role="alert" className="text-sm text-red-600">
          {failed}
        </span>
      )}
      <button
        type="button"
        onClick={() => connect()}
        disabled={!ready || going !== null}
        title={
          list.isError
            ? "Chưa tải được danh sách page, nên chưa biết máy chủ đã sẵn sàng kết nối Zalo chưa."
            : list.data && !ready
              ? "Máy chủ chưa đặt ZALO_APP_ID, ZALO_APP_SECRET và CHANNEL_SECRET_KEY"
              : undefined
        }
        className="flex h-10 items-center gap-1.5 rounded-md bg-[#3dab8c] px-4 text-sm font-medium text-white hover:bg-[#33967a] disabled:cursor-not-allowed disabled:opacity-50"
      >
        {going ? <Loader2 className="size-4 animate-spin" /> : <Plus className="size-4" />}
        Thêm kết nối Zalo OA
      </button>
    </>
  );
}

export function PageConnections() {
  const qc = useQueryClient();
  const list = useConnections();
  const [platform, setPlatform] = useState<Platform | null>(null);
  const [tab, setTab] = useState<Tab>("all");
  const { going, failed, connect } = useZaloConnect();
  const [leaving, setLeaving] = useState<ConnectionDto | null>(null);

  if (list.error instanceof HttpError && list.error.status === 403)
    return <p className="rounded-md bg-amber-50 px-4 py-3 text-amber-800">{explain(list.error)}</p>;
  if (list.isError)
    return (
      <p className="rounded-md bg-red-50 px-4 py-3 text-red-700">
        Không tải được danh sách page.{" "}
        <button type="button" className="underline" onClick={() => list.refetch()}>
          Thử lại
        </button>
      </p>
    );
  if (!list.data)
    return (
      <div className="flex justify-center py-10 text-slate-400">
        <Loader2 className="size-6 animate-spin" />
      </div>
    );

  const { pages, zalo } = list.data;
  const ofPlatform = platform ? pages.filter((p) => p.platform === platform) : pages;
  const shown = inTab(ofPlatform, tab);
  const care = needingCare(pages);
  const careCount = inTab(ofPlatform, "care").length;

  return (
    <div className="flex min-h-full flex-col gap-3 text-sm">
      {failed && (
        <p role="alert" className="rounded-md bg-red-50 px-4 py-2.5 text-red-700">
          {failed}
        </p>
      )}
      {care.length > 0 && (
        <div role="alert" className="flex items-start gap-2 rounded-md bg-red-50 px-4 py-3 text-red-800 ring-1 ring-red-200">
          <AlertTriangle className="mt-0.5 size-4 shrink-0" />
          <span>
            {care.length === 1 ? `Page "${care[0].name}"` : `${care.length} page`} đang không nhận và gửi được tin. Mở{" "}
            <Settings className="inline size-3.5" /> và chọn <b>Kết nối lại</b>, rồi cấp quyền lại trên Zalo.
          </span>
        </div>
      )}
      {!zalo.canConnect && (
        <p className="rounded-md bg-amber-50 px-4 py-2.5 text-amber-800">
          Để kết nối Zalo OA từ đây, máy chủ cần ZALO_APP_ID, ZALO_APP_SECRET và CHANNEL_SECRET_KEY, và Callback URL của ứng
          dụng trên Zalo for Developers phải là <code className="rounded bg-white/70 px-1">{origin()}{zalo.callbackPath}</code>.
        </p>
      )}
      {!zalo.webhook && zalo.canConnect && (
        <p className="rounded-md bg-amber-50 px-4 py-2.5 text-amber-800">
          Máy chủ chưa đặt ZALO_OA_SECRET_KEY: page Zalo OA kết nối được nhưng sẽ không nhận được tin mới.
        </p>
      )}

      <div className="flex min-h-[560px] flex-1 overflow-hidden rounded-md bg-white">
        <nav className="w-[260px] shrink-0 border-r border-slate-200" aria-label="Nền tảng">
          {([[null, "Tất cả"], ...CONNECTABLE] as [Platform | null, string][]).map(([k, name]) => (
            <button
              key={k ?? "all"}
              type="button"
              onClick={() => setPlatform(k)}
              aria-current={platform === k}
              className={cn(
                "flex h-[47px] w-full items-center gap-3 px-5 text-left text-zinc-800 hover:bg-slate-50",
                platform === k && "bg-slate-100",
              )}
            >
              {k && <PlatformBadge platform={k} className="size-[18px] rounded-[5px]" />}
              {name}
            </button>
          ))}
        </nav>

        <section className="flex min-w-0 flex-1 flex-col">
          <div className="grid grid-cols-4 border-b border-slate-200" role="tablist">
            {TABS.map(([k, name]) => (
              <button
                key={k}
                type="button"
                role="tab"
                aria-selected={tab === k}
                onClick={() => setTab(k)}
                className={cn(
                  "-mb-px flex h-[46px] items-center justify-center gap-2 border-b-2 text-zinc-500 hover:text-zinc-800",
                  tab === k ? "border-[#1677ff] text-zinc-800" : "border-transparent",
                )}
              >
                {name}
                {k === "care" && careCount > 0 && (
                  <span className="grid size-5 place-items-center rounded-full bg-[#f08a8a] text-xs font-medium text-white">
                    {careCount}
                  </span>
                )}
              </button>
            ))}
          </div>

          <div className="flex items-center justify-between px-5 pt-3 pb-1 font-medium">
            <span>
              {platform ? CONNECTABLE.find(([k]) => k === platform)?.[1] : "Tất cả page"} ({shown.length})
            </span>
            <span>Trạng thái</span>
          </div>

          <ul className="min-h-0 flex-1 overflow-y-auto">
            {shown.length === 0 && (
              <li className="px-5 py-10 text-center text-slate-500">
                {pages.length === 0 ? "Chưa có page nào. Bấm “Thêm kết nối Zalo OA” để kết nối page đầu tiên." : "Không có page nào ở đây."}
              </li>
            )}
            {shown.map((p) => (
              <Row
                key={p.id}
                page={p}
                busy={going === p.id}
                canConnect={zalo.canConnect && going === null}
                onReconnect={() => connect(p.id)}
                onDisconnect={() => setLeaving(p)}
              />
            ))}
          </ul>
        </section>
      </div>

      {leaving && (
        <Disconnect
          page={leaving}
          onClose={() => setLeaving(null)}
          onDone={() => {
            setLeaving(null);
            qc.invalidateQueries({ queryKey: qk.connections });
            qc.invalidateQueries({ queryKey: qk.pages });
          }}
        />
      )}
    </div>
  );
}

const origin = () => (typeof window === "undefined" ? "" : window.location.origin);

/** The second line under a page's state: why it is not working, or when it last got a message. */
function stateNote(p: ConnectionDto): string | null {
  if (p.source === "config") return "Từ cấu hình máy chủ";
  if (p.status === "disconnected") return p.statusCheckedAt ? `Ngắt lúc ${when(p.statusCheckedAt)}` : null;
  if (p.status !== "active" && p.statusDetail) return p.statusDetail;
  return p.lastEventAt ? `Tin gần nhất ${when(p.lastEventAt)}` : "Chưa nhận tin nào";
}

function Row({
  page: p,
  busy,
  canConnect,
  onReconnect,
  onDisconnect,
}: {
  page: ConnectionDto;
  busy: boolean;
  canConnect: boolean;
  onReconnect: () => void;
  onDisconnect: () => void;
}) {
  const s = statusOf(p);
  const note = stateNote(p);
  const actions = canReconnect(p) || canDisconnect(p);
  return (
    <li className={cn("flex items-center gap-3 px-5 py-2", p.status === "disconnected" && "opacity-70")}>
      <Avatar page={p} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-zinc-900">{p.name}</span>
        <span className="block truncate text-slate-500">{p.externalId ?? p.id}</span>
      </span>
      <span className="max-w-[300px] text-right">
        <span className={cn("block", TONE[s.tone])}>{s.label}</span>
        {note && (
          <span title={note} className={cn("block truncate text-xs", s.tone === "bad" ? "text-red-500" : "text-slate-500")}>
            ({note})
          </span>
        )}
      </span>
      <span className="w-12 shrink-0">
        {actions && (
          <Menu
            title="Thao tác"
            className="flex items-center gap-0.5 rounded px-1 py-1 text-zinc-600 hover:bg-slate-100"
            panelClassName="right-0 min-w-48"
            button={
              <>
                {busy ? <Loader2 className="size-4 animate-spin" /> : <Settings className="size-4" strokeWidth={1.75} />}
                <ChevronDown className="size-3.5" />
              </>
            }
          >
            {(close) => (
              <>
                {canReconnect(p) && (
                  <MenuItem
                    disabled={!canConnect}
                    onClick={() => {
                      close();
                      onReconnect();
                    }}
                  >
                    <RefreshCw className="size-4" strokeWidth={1.75} /> Kết nối lại
                  </MenuItem>
                )}
                {canDisconnect(p) && (
                  <MenuItem
                    danger
                    onClick={() => {
                      close();
                      onDisconnect();
                    }}
                  >
                    <Unplug className="size-4" strokeWidth={1.75} /> Ngắt kết nối
                  </MenuItem>
                )}
              </>
            )}
          </Menu>
        )}
      </span>
    </li>
  );
}

function Disconnect({ page, onClose, onDone }: { page: ConnectionDto; onClose: () => void; onDone: () => void }) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const go = async () => {
    setBusy(true);
    setFailed(null);
    try {
      await api.disconnectPage(page.id);
      onDone();
    } catch (e) {
      // 404: already disconnected, by someone else or another tab.
      if (e instanceof HttpError && e.status === 404) return onDone();
      setFailed(explain(e, "Chưa ngắt được kết nối. Hãy thử lại."));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Ngắt kết nối page" onClose={onClose}>
      <div className="space-y-3 px-5 py-4">
        <p>
          Ngắt kết nối <b>{page.name}</b>? MTMPage sẽ xóa mã truy cập của page: không nhận và không gửi được tin của page này
          nữa. Các hội thoại cũ vẫn được giữ, và có thể kết nối lại page bất cứ lúc nào.
        </p>
        {failed && (
          <p role="alert" className="text-red-600">
            {failed}
          </p>
        )}
      </div>
      <div className="flex justify-end gap-2 border-t border-slate-200 px-5 py-3">
        <button type="button" onClick={onClose} className="rounded-md border border-slate-300 px-4 py-2 hover:bg-slate-50">
          Hủy
        </button>
        <button
          type="button"
          onClick={go}
          disabled={busy}
          className="flex items-center gap-2 rounded-md bg-red-600 px-4 py-2 font-medium text-white hover:bg-red-700 disabled:opacity-50"
        >
          {busy && <Loader2 className="size-4 animate-spin" />}
          Ngắt kết nối
        </button>
      </div>
    </Dialog>
  );
}

/** The page's picture, with its platform's letter at the top left, as Vpage shows it. */
function Avatar({ page }: { page: ConnectionDto }) {
  return (
    <span className="relative shrink-0">
      {page.avatarUrl ? (
        // eslint-disable-next-line @next/next/no-img-element -- the platform's picture, any host
        <img src={page.avatarUrl} alt="" className="size-9 rounded-full object-cover" />
      ) : (
        <span className={cn("flex size-9 items-center justify-center rounded-full text-xs font-semibold text-white", avatarColor(page.id))}>
          {initials(page.name)}
        </span>
      )}
      <PlatformBadge platform={page.platform} className="absolute -top-1 -left-1 size-4 ring-2 ring-white" />
    </span>
  );
}
