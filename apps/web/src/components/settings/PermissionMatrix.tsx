"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Folder } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, HttpError, type PermissionGroup, type Right } from "@/lib/api";
import { cn } from "@/lib/utils";
import { groupsKey } from "./staffKeys";

const permissionsKey = [...groupsKey, "rights"] as const;

/** The director group always keeps the right to manage staff, so that someone can always get in. */
const kept = (g: PermissionGroup, key: string) =>
  g.kind === "director" && key === "staff.manage";

/**
 * Cài đặt > Nhân viên > Phân quyền, as on Vpage: features down, groups across. A tick is saved at once.
 * Every group can be changed, built-in or not; only the director group's right to manage staff is fixed.
 */
export function PermissionMatrix() {
  const qc = useQueryClient();
  const data = useQuery({ queryKey: permissionsKey, queryFn: api.permissions });
  const [failed, setFailed] = useState<string | null>(null);
  /** "groupId/key" being saved. */
  const [saving, setSaving] = useState<Set<string>>(new Set());

  if (data.isPending)
    return <p className="p-8 text-center text-zinc-500">Đang tải...</p>;
  if (data.isError)
    return (
      <p className="p-8 text-center text-red-600">Không tải được phân quyền.</p>
    );

  const { items: groups, rights } = data.data;
  const sections = [...new Set(rights.map((r) => r.section))].map((name) => ({
    name,
    rights: rights.filter((r) => r.section === name),
  }));

  const set = async (
    group: PermissionGroup,
    keys: string[],
    granted: boolean,
  ) => {
    setFailed(null);
    const ids = keys.map((k) => `${group.id}/${k}`);
    setSaving((s) => new Set([...s, ...ids]));
    // Shown at once; the list is reloaded after.
    qc.setQueryData(
      permissionsKey,
      (old: typeof data.data | undefined) =>
        old && {
          ...old,
          items: old.items.map((g) =>
            g.id !== group.id
              ? g
              : {
                  ...g,
                  rights: granted
                    ? [...new Set([...g.rights, ...keys])]
                    : g.rights.filter((k) => !keys.includes(k)),
                },
          ),
        },
    );
    try {
      for (const k of keys) await api.setRight(group.id, k, granted);
    } catch (e) {
      setFailed(
        e instanceof HttpError && e.status > 0 && e.status < 500
          ? e.message
          : "Chưa lưu được. Hãy thử lại.",
      );
    } finally {
      setSaving((s) => new Set([...s].filter((x) => !ids.includes(x))));
      qc.invalidateQueries({ queryKey: groupsKey });
    }
  };

  return (
    <div>
      {failed && (
        <p className="border-b border-slate-200 bg-red-50 px-5 py-2.5 text-red-700">
          {failed}
        </p>
      )}
      <div className="max-h-[calc(100vh-220px)] overflow-auto">
        <table className="w-full border-collapse text-[15px]">
          <thead className="sticky top-0 z-10 bg-white">
            <tr className="border-b-2 border-slate-200">
              <th className="w-[40%] min-w-[260px] border-r border-slate-200 px-4 py-3 text-left font-semibold">
                TÍNH NĂNG
              </th>
              {groups.map((g) => (
                <th
                  key={g.id}
                  className="min-w-[150px] border-r border-slate-200 px-2 py-2.5 font-medium last:border-r-0"
                >
                  <div>{g.name}</div>
                  <div className="text-xs font-normal text-zinc-500">
                    ({g.staffCount} Nhân viên
                    {g.active ? "" : ", ngừng hoạt động"})
                  </div>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {sections.map((section) => (
              <Section
                key={section.name}
                name={section.name}
                cells={groups.map((g) => {
                  // The ones this group can change.
                  const keys = section.rights
                    .map((r) => r.key)
                    .filter((k) => !kept(g, k));
                  const all = section.rights.map((r) => r.key);
                  const have = all.filter((k) => g.rights.includes(k)).length;
                  return (
                    <Cell key={g.id} header>
                      <Box
                        checked={have === all.length}
                        mixed={have > 0 && have < all.length}
                        fixed={keys.length === 0}
                        title={`${section.name} · ${g.name}`}
                        onChange={(on) => set(g, keys, on)}
                      />
                    </Cell>
                  );
                })}
              >
                {section.rights.map((right: Right) => (
                  <tr key={right.key} className="border-b border-slate-200">
                    <td className="border-r border-slate-200 py-3 pr-4 pl-12">
                      {right.label}
                    </td>
                    {groups.map((g) => (
                      <Cell key={g.id}>
                        <Box
                          checked={g.rights.includes(right.key)}
                          fixed={kept(g, right.key)}
                          busy={saving.has(`${g.id}/${right.key}`)}
                          title={`${right.label} · ${g.name}`}
                          onChange={(on) => set(g, [right.key], on)}
                        />
                      </Cell>
                    ))}
                  </tr>
                ))}
              </Section>
            ))}
          </tbody>
        </table>
      </div>
      <p className="border-t border-slate-200 px-5 py-3 text-sm text-zinc-600">
        Tích hay bỏ tích là lưu ngay. Nhóm Giám đốc luôn có quyền quản lý nhân
        viên. Quyền mới có hiệu lực sau vài giây; trang đang mở cần tải lại để
        ẩn hoặc hiện nút tương ứng.
      </p>
    </div>
  );
}

/** A section row (folder) with one cell per group, then its rows. */
function Section({
  name,
  cells,
  children,
}: {
  name: string;
  cells: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <>
      <tr className="border-b border-slate-200 bg-[#eef1f6]">
        <td className="border-r border-slate-200 px-4 py-3">
          <span className="flex items-center gap-2">
            <Folder className="size-[18px] fill-[#0d7bff] text-[#0d7bff]" />
            {name}
          </span>
        </td>
        {cells}
      </tr>
      {children}
    </>
  );
}

function Cell({
  header,
  children,
}: {
  header?: boolean;
  children: React.ReactNode;
}) {
  return (
    <td
      className={cn(
        "border-r border-slate-200 text-center last:border-r-0",
        header && "bg-[#eef1f6]",
      )}
    >
      {children}
    </td>
  );
}

function Box({
  checked,
  mixed,
  fixed,
  busy,
  title,
  onChange,
}: {
  checked: boolean;
  mixed?: boolean;
  fixed?: boolean;
  busy?: boolean;
  title: string;
  onChange: (on: boolean) => void;
}) {
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (ref.current) ref.current.indeterminate = !!mixed;
  }, [mixed]);
  // A disabled checkbox loses its colour in Chrome: drawn here, light blue as on Vpage.
  if (fixed)
    return (
      <span
        role="checkbox"
        aria-checked={checked}
        aria-disabled
        aria-label={title}
        title="Nhóm Giám đốc luôn có quyền này"
        className={cn(
          "inline-flex size-[18px] cursor-not-allowed items-center justify-center rounded-[3px] align-middle",
          checked ? "bg-[#8ec0f7]" : "border border-slate-300 bg-white",
        )}
      >
        {checked && <Check className="size-3.5 text-white" strokeWidth={3.5} />}
      </span>
    );
  return (
    <input
      ref={ref}
      type="checkbox"
      aria-label={title}
      checked={checked}
      disabled={busy}
      onChange={(e) => onChange(e.target.checked)}
      className="size-[18px] cursor-pointer align-middle accent-[#0d7bff]"
    />
  );
}
