import { Save } from "lucide-react";
import { useState } from "react";
import type { Label, LabelGroup, LabelInput } from "@/lib/api";
import { cn } from "@/lib/utils";
import { Dialog } from "./Dialog";
import { LabelBlock } from "./LabelBlock";

/** Same limit as the API (domain::label_name). */
const MAX_NAME = 50;
const INPUT = "h-10 w-full rounded border border-slate-300 px-3 outline-none focus:border-[#0d7bff]";

type DialogProps = { busy: boolean; failed: string | null; onClose: () => void };

/** What all of them have: the fields, why it was not saved, and the button. */
function FormDialog({
  title,
  submit = "Lưu",
  danger,
  wide,
  busy,
  failed,
  onClose,
  onSubmit,
  children,
}: DialogProps & { title: string; submit?: string; danger?: boolean; wide?: boolean; onSubmit: () => void; children: React.ReactNode }) {
  return (
    <Dialog title={title} wide={wide} onClose={onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit();
        }}
      >
        <div className="space-y-5 p-5">
          {children}
          {failed && <p className="text-red-600">{failed}</p>}
        </div>
        <div className="flex justify-end gap-2 border-t border-slate-200 bg-slate-100 px-5 py-4">
          {danger && (
            <button type="button" onClick={onClose} className="h-10 rounded border border-slate-300 bg-white px-4 hover:bg-slate-50">
              Hủy
            </button>
          )}
          <button
            type="submit"
            disabled={busy}
            className={cn(
              "flex h-10 items-center gap-2 rounded px-4 font-medium text-white disabled:opacity-50",
              danger ? "bg-red-600 hover:bg-red-700" : "bg-[#0d7bff] hover:bg-[#0a68d8]",
            )}
          >
            {!danger && <Save className="size-4" />}
            {submit}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function NameInput({ title, value, onChange }: { title: string; value: string; onChange: (v: string) => void }) {
  return (
    <label className="block">
      <span className="mb-2 block">{title}</span>
      <input required pattern=".*\S.*" maxLength={MAX_NAME} value={value} onChange={(e) => onChange(e.target.value)} className={INPUT} />
    </label>
  );
}

function ColorInput({ title, value, onChange }: { title: string; value: string; onChange: (v: string) => void }) {
  return (
    <label className="block">
      <span className="mb-2 block">{title}</span>
      <input
        type="color"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="h-10 w-full cursor-pointer rounded border border-slate-300 bg-white p-1 [&::-webkit-color-swatch]:rounded [&::-webkit-color-swatch-wrapper]:p-0"
      />
    </label>
  );
}

export function LabelDialog({ label, onSave, ...dialog }: DialogProps & { label?: Label; onSave: (input: LabelInput) => void }) {
  const [name, setName] = useState(label?.name ?? "");
  const [shortcut, setShortcut] = useState(label?.shortcut ?? "");
  const [background, setBackground] = useState(label?.background ?? "#2e3192");
  const [color, setColor] = useState(label?.color ?? "#ffffff");
  return (
    <FormDialog
      {...dialog}
      wide
      title={label ? "Sửa nhãn hội thoại" : "Thêm nhãn hội thoại"}
      onSubmit={() =>
        onSave({ name: name.trim(), shortcut: shortcut || null, background, color, position: label?.position, enabled: label?.enabled ?? true })
      }
    >
      <div className="flex items-center justify-center gap-2.5 text-base font-medium">
        Xem trước
        <LabelBlock label={{ name: name.trim() || "Tên nhãn", background, color }} />
      </div>
      <NameInput title="Tên nhãn" value={name} onChange={setName} />
      <label className="block">
        <span className="mb-2 block">Phím tắt: Alt + hoặc Option + (với macOS)</span>
        {/* The last character typed takes the place of the one before. */}
        <input
          value={shortcut}
          onChange={(e) => {
            const key = e.target.value.slice(-1).toUpperCase();
            if (key === "" || /^[1-9A-Z]$/.test(key)) setShortcut(key);
          }}
          className={INPUT}
        />
        <span className="mt-1.5 block text-xs text-slate-500">Phím tắt chỉ nhập một ký tự dạng số hoặc chữ, giới hạn 1-9 và A-Z.</span>
      </label>
      <div className="grid grid-cols-2 gap-5">
        <ColorInput title="Màu nền" value={background} onChange={setBackground} />
        <ColorInput title="Màu chữ" value={color} onChange={setColor} />
      </div>
      <BlockCustomer />
    </FormDialog>
  );
}

/** Display only: blocking needs a real channel. */
function BlockCustomer() {
  return (
    <div className="space-y-4">
      <p className="rounded border border-[#8ed1dc] bg-[#e6f4f7] px-5 py-4 leading-relaxed text-[#0f6b7c]">
        Báo cáo người dùng spam lên Meta sẽ giúp giảm hiển thị quảng cáo đến những khách đã bị gắn nhãn spam và tiết kiệm ngân sách quảng cáo.
      </p>
      <div className="flex items-center gap-2.5">
        <button type="button" role="switch" aria-checked={false} disabled className="flex h-5 w-9 cursor-not-allowed items-center rounded-full border border-slate-300 p-0.5">
          <span className="size-3.5 rounded-full bg-slate-400" />
        </button>
        Chặn khách hàng
        <span className="rounded bg-amber-100 px-2 py-0.5 text-xs text-amber-800">Chưa dùng được: cần kết nối kênh thật</span>
      </div>
      <div className="space-y-2.5 text-slate-500">
        <label className="flex cursor-not-allowed gap-3.5">
          <input type="radio" disabled className="mt-1 shrink-0" />
          <span>
            <b>Chặn tin nhắn:</b> Khi hội thoại được gắn nhãn có chọn Chặn tin nhắn, hệ thống sẽ tự động chặn nhắn tin với page, khách không thể nhắn tin
            nhưng vẫn xem bài viết.
          </span>
        </label>
        <label className="flex cursor-not-allowed gap-3.5">
          <input type="radio" disabled className="mt-1 shrink-0" />
          <span>
            <b>Khóa tài khoản:</b> Khi hội thoại được gắn nhãn Khóa tài khoản, hệ thống khóa hoàn toàn tương tác với page.
          </span>
        </label>
      </div>
    </div>
  );
}

export function GroupDialog({ group, onSave, ...dialog }: DialogProps & { group?: LabelGroup; onSave: (name: string) => void }) {
  const [name, setName] = useState(group?.name ?? "");
  return (
    <FormDialog {...dialog} title={group ? "Đổi tên nhóm" : "Thêm nhóm"} onSubmit={() => onSave(name.trim())}>
      <NameInput title="Tên nhóm" value={name} onChange={setName} />
    </FormDialog>
  );
}

export function CopyDialog({
  count,
  targets,
  onSave,
  ...dialog
}: DialogProps & { count: number; targets: LabelGroup[]; onSave: (to: number) => void }) {
  const [to, setTo] = useState(targets[0].id);
  return (
    <FormDialog {...dialog} title={`Sao chép ${count} nhãn`} submit="Sao chép" onSubmit={() => onSave(to)}>
      <label className="block">
        <span className="mb-2 block">Sang nhóm</span>
        <select value={to} onChange={(e) => setTo(Number(e.target.value))} className={INPUT}>
          {targets.map((g) => (
            <option key={g.id} value={g.id}>
              {g.name}
            </option>
          ))}
        </select>
      </label>
      <p className="text-slate-600">Nhãn trùng tên thì bỏ qua. Phím tắt đã dùng ở nhóm kia thì để trống.</p>
    </FormDialog>
  );
}

export function DeleteDialog({ title, onConfirm, children, ...dialog }: DialogProps & { title: string; onConfirm: () => void; children: React.ReactNode }) {
  return (
    <FormDialog {...dialog} title={title} submit="Xóa" danger onSubmit={onConfirm}>
      <p>{children}</p>
    </FormDialog>
  );
}
