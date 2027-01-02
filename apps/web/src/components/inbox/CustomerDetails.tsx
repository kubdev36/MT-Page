import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Copy, Loader2, Mail, MapPin, Pencil, Phone } from "lucide-react";
import { useState } from "react";
import { api, type ConversationDto, type CustomerInput } from "@/lib/api";
import { inputOf, saveCustomer, saveProblem } from "@/lib/customer";
import { changedFields } from "@/lib/customer-change";
import { shortDateTime } from "@/lib/format";
import { useCan } from "@/lib/me";
import { qk } from "@/lib/realtime";

/** Same limit as the API (domain::contacts). */
const MAX_ADDRESS = 300;

/** The name is shown and changed in the chat header (ChatHeader). */
type Field = Exclude<keyof CustomerInput, "name">;

const FIELDS: { key: Field; label: string; Icon: typeof Phone; max: number; type?: string }[] = [
  { key: "phone", label: "Số điện thoại", Icon: Phone, max: 20, type: "tel" },
  { key: "email", label: "Email", Icon: Mail, max: 254, type: "email" },
  { key: "address", label: "Địa chỉ", Icon: MapPin, max: MAX_ADDRESS },
];

/**
 * Thông tin khách hàng. The phone and email are taken from what the customer writes until a staff member types
 * one; the other numbers they wrote are listed, and one click makes one the main phone.
 */
export function CustomerDetails({ conversation: c }: { conversation: ConversationDto }) {
  const qc = useQueryClient();
  const canEdit = useCan("customer.edit");
  const stored = c.id > 0;
  const query = useQuery({ queryKey: qk.customer(c.id), queryFn: () => api.customer(c.id), enabled: stored });
  const customer = query.data;
  const [form, setForm] = useState<CustomerInput | null>(null);
  // What the form showed when opened: only the fields changed from it are sent.
  const [opened, setOpened] = useState<CustomerInput | null>(null);
  const [focus, setFocus] = useState<Field>("phone");
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  // Not the name: it may have been changed in the header meanwhile.
  const save = async (form: CustomerInput, opened: CustomerInput) => {
    const change = changedFields(opened, form);
    delete change.name;
    setProblem(null);
    if (Object.keys(change).length === 0) {
      setForm(null);
      return;
    }
    setSaving(true);
    try {
      await saveCustomer(qc, c, change);
      setForm(null);
    } catch (e) {
      setProblem(saveProblem(e));
    } finally {
      setSaving(false);
    }
  };

  if (!stored || query.isPending) {
    return (
      <div className="border-b border-slate-200 p-2.5 text-sm text-slate-400">
        {stored ? <Loader2 className="size-4 animate-spin" /> : "Đang tạo hội thoại…"}
      </div>
    );
  }
  if (query.isError || !customer) {
    return <div className="border-b border-slate-200 p-2.5 text-sm text-red-600">Chưa tải được thông tin khách hàng.</div>;
  }

  if (form) {
    return (
      <form
        aria-label="Sửa thông tin khách hàng"
        className="flex flex-col gap-2 border-b border-slate-200 p-2.5"
        onSubmit={(e) => {
          e.preventDefault();
          void save(form, opened ?? form);
        }}
      >
        {FIELDS.map(({ key, label, Icon, max, type }) => (
          <label key={key} className="flex h-9 items-center overflow-hidden rounded border border-slate-300 text-sm focus-within:border-[#1677ff]">
            <span className="flex h-full w-10 shrink-0 items-center justify-center bg-slate-50 text-slate-500" title={label}>
              <Icon className="size-3.5" />
            </span>
            <input
              // The field whose pencil was clicked.
              autoFocus={key === focus}
              aria-label={label}
              placeholder={label}
              type={type ?? "text"}
              maxLength={max}
              value={form[key] ?? ""}
              onChange={(e) => setForm({ ...form, [key]: e.target.value })}
              className="h-full flex-1 px-3 outline-none placeholder:text-slate-400"
            />
          </label>
        ))}
        {problem && <p className="text-xs text-red-600">{problem}</p>}
        <div className="flex justify-end gap-2">
          <button type="button" onClick={() => setForm(null)} className="rounded border border-slate-300 px-3 py-1 text-sm">
            Hủy
          </button>
          <button type="submit" disabled={saving} className="flex items-center gap-1.5 rounded bg-[#1677ff] px-3 py-1 text-sm text-white disabled:opacity-60">
            {saving && <Loader2 className="size-3.5 animate-spin" />}
            Lưu
          </button>
        </div>
      </form>
    );
  }

  const others = customer.phones.filter((p) => p.phone !== customer.phone);
  return (
    <section aria-label="Thông tin khách hàng" className="border-b border-slate-200 p-2.5 text-sm">
      <dl className="flex flex-col gap-2">
        {FIELDS.map(({ key, label, Icon }) => {
          const value = customer[key];
          // Phone and email may come from the customer's messages.
          const auto = value && ((key === "phone" && !customer.phoneByStaff) || (key === "email" && !customer.emailByStaff));
          return (
            <div key={key} className="flex min-h-9 items-stretch overflow-hidden rounded border border-slate-300 bg-slate-50">
              <dt className="flex w-10 shrink-0 items-center justify-center text-slate-500" title={label}>
                <Icon className="size-3.5" />
                <span className="sr-only">{label}</span>
              </dt>
              <dd className="flex min-w-0 flex-1 items-center gap-1">
                <span className="min-w-0 flex-1 px-1 py-1.5 break-words" data-testid={`customer-${key}`}>
                  {value ?? <span className="text-slate-400">{label}</span>}
                </span>
                {auto && <span className="mr-1 shrink-0 text-[11px] text-slate-400">Tự nhận từ tin nhắn</span>}
                {value && (key === "phone" || key === "email") && <CopyButton text={value} />}
                {canEdit && (
                  <button
                    type="button"
                    title={`Sửa ${label.toLowerCase()}`}
                    onClick={() => {
                      setFocus(key);
                      setForm(inputOf(customer));
                      setOpened(inputOf(customer));
                    }}
                    className="flex w-9 shrink-0 items-center justify-center self-stretch text-[#1677ff] hover:bg-blue-50"
                  >
                    <Pencil className="size-3.5" />
                  </button>
                )}
              </dd>
            </div>
          );
        })}
      </dl>
      {others.length > 0 && (
        <div className="mt-2">
          <div className="px-1 text-xs text-slate-500">Số khác khách đã gửi</div>
          <ul aria-label="Số khác khách đã gửi" className="mt-1 flex flex-col gap-0.5">
            {others.map((p) => (
              <li key={p.phone} className="flex items-center gap-2 rounded px-1 py-0.5 hover:bg-slate-50">
                <span className="flex-1">{p.phone}</span>
                <span className="text-[11px] text-slate-400">{shortDateTime(p.firstSeenAt)}</span>
                <CopyButton text={p.phone} />
                {canEdit && (
                  <button
                    type="button"
                    disabled={saving}
                    onClick={() => void save({ ...inputOf(customer), phone: p.phone }, inputOf(customer))}
                    className="text-xs text-[#1677ff] hover:underline disabled:opacity-50"
                  >
                    Đặt làm số chính
                  </button>
                )}
              </li>
            ))}
          </ul>
        </div>
      )}
      {problem && <p className="mt-1 text-xs text-red-600">{problem}</p>}
    </section>
  );
}

function CopyButton({ text }: { text: string }) {
  const [done, setDone] = useState(false);
  return (
    <button
      type="button"
      title="Sao chép"
      onClick={() =>
        void navigator.clipboard?.writeText(text).then(() => {
          setDone(true);
          setTimeout(() => setDone(false), 1500);
        })
      }
      className="flex h-7 w-7 items-center justify-center text-slate-500 hover:text-zinc-800"
    >
      {done ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
    </button>
  );
}
