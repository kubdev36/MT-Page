import { BookOpen, ChevronDown, File as FileIcon, Image as ImageIcon, Plus, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { PickedFiles } from "@/components/inbox/PickedFiles";
import { Tile } from "@/components/inbox/SharedMedia";
import { api, FILE_EXTENSIONS, IMAGE_TYPES, type QuickMessage, type QuickMessageInput } from "@/lib/api";
import { addPicked, fromServer, type PickedFile, release } from "@/lib/files";
import { QUICK_KEYWORDS } from "@/lib/quick";
import { cn } from "@/lib/utils";
import { readXlsx } from "@/lib/xlsx";
import { Dialog } from "./Dialog";
import { type DialogProps, FormDialog, INPUT } from "./LabelDialogs";
import { fromSheet, type SheetRow } from "./quickSheet";

/** Same limits as the API (domain::clean_quick_message, MAX_REPLY_CHARS). */
const MAX_TITLE = 100;
const MAX_CATEGORY = 50;
const MAX_TEXT = 2000;
const MAX_CHILDREN = 10;
/** Hidden for now, at the user's request (18/12/2026): a Facebook Messenger feature, the POC has Zalo only. */
const SHOW_REQUEST_INFO = false;

type Part = { content: string; files: PickedFile[] };
/** The text box a keyword goes into: the one last used. */
type Target = { el: HTMLTextAreaElement; set: (text: string) => void };

const TEXTAREA = "block w-full resize-y rounded border border-slate-300 px-3 py-2.5 leading-5 outline-none placeholder:text-slate-400 focus:border-[#0d7bff]";

/** A box with its name on the border, as Vpage draws them. */
function Floating({ label, gray, className, children }: { label: string; gray?: boolean; className?: string; children: React.ReactNode }) {
  return (
    <div className={cn("relative flex h-[42px] items-center rounded border border-slate-300 px-3", gray ? "bg-slate-100" : "bg-white", className)}>
      <span
        className={cn(
          "pointer-events-none absolute -top-2 left-3 px-1 text-xs leading-4 text-slate-500",
          gray ? "bg-gradient-to-b from-white from-50% to-slate-100 to-50%" : "bg-white",
        )}
      >
        {label}
      </span>
      {children}
    </div>
  );
}

function Swatch({ label, value, onChange }: { label: string; value: string; onChange: (v: string) => void }) {
  return (
    <Floating label={label}>
      <label title={value} style={{ backgroundColor: value }} className="relative block h-6 w-full cursor-pointer rounded-md border border-slate-500">
        <input type="color" value={value} onChange={(e) => onChange(e.target.value)} className="absolute inset-0 size-full cursor-pointer opacity-0" />
      </label>
    </Floating>
  );
}

/** "Đính kèm ảnh" or "Đính kèm file": what was picked, then the button. */
function Attach({ kind, files, onChange, onNotice }: { kind: PickedFile["type"]; files: PickedFile[]; onChange: (f: PickedFile[]) => void; onNotice: (n: string | null) => void }) {
  const input = useRef<HTMLInputElement>(null);
  const mine = files.filter((f) => f.type === kind);
  const others = files.filter((f) => f.type !== kind);
  // Images first, as a reply shows them.
  const join = (sub: PickedFile[]) => (kind === "image" ? [...sub, ...others] : [...others, ...sub]);
  const Icon = kind === "image" ? ImageIcon : FileIcon;
  return (
    <div>
      <div className="mb-2 font-medium">{kind === "image" ? "Đính kèm ảnh" : "Đính kèm file"}</div>
      <div className="flex flex-wrap items-start gap-2.5">
        {mine.length > 0 && <PickedFiles picked={mine} onChange={(sub) => onChange(join(sub))} />}
        <button
          type="button"
          onClick={() => input.current?.click()}
          title={kind === "image" ? "JPEG, PNG, GIF, WebP, tối đa 10 MB" : "PDF, DOC, DOCX, CSV, tối đa 5 MB"}
          className="flex size-[60px] flex-col items-center justify-center gap-1 rounded border border-slate-200 text-xs hover:bg-slate-50"
        >
          <Icon className="size-4" />
          {kind === "image" ? "Chọn ảnh" : "Chọn file"}
        </button>
        <input
          ref={input}
          type="file"
          accept={(kind === "image" ? IMAGE_TYPES : FILE_EXTENSIONS).join(",")}
          multiple
          hidden
          onChange={(e) => {
            const { picked, notice } = addPicked(files, [...(e.target.files ?? [])]);
            onChange(picked);
            onNotice(notice);
            e.target.value = "";
          }}
        />
      </div>
    </div>
  );
}

/** `onSave` gets the work to do: the new pictures and files are uploaded first. */
export function QuickDialog({
  message,
  categories,
  onSave,
  ...dialog
}: DialogProps & { message?: QuickMessage; categories: string[]; onSave: (input: () => Promise<QuickMessageInput>) => void }) {
  const [title, setTitle] = useState(message?.title ?? "");
  const [shortcut, setShortcut] = useState(message?.shortcut ?? "");
  const [category, setCategory] = useState(message?.category ?? "");
  const [newCategory, setNewCategory] = useState<string | null>(null);
  const [background, setBackground] = useState(message?.background ?? "#2e8b57");
  const [color, setColor] = useState(message?.color ?? "#ffffff");
  const [textFirst, setTextFirst] = useState(message?.textFirst ?? false);
  const [main, setMain] = useState<Part>({ content: message?.content ?? "", files: fromServer(message?.attachments ?? [], false) });
  const [children, setChildren] = useState<Part[]>(
    () => message?.children.map((c) => ({ content: c.content, files: fromServer(c.attachments, false) })) ?? [],
  );
  const [notice, setNotice] = useState<string | null>(null);
  // Pictures picked here are object URLs: released when the dialog goes (saved or cancelled). Uploading reads the
  // File itself, not its URL, so a save still running then is not hurt.
  const files = useRef<PickedFile[]>([]);
  useEffect(() => {
    files.current = [...main.files, ...children.flatMap((c) => c.files)];
  });
  useEffect(() => () => files.current.forEach(release), []);
  const mainBox = useRef<HTMLTextAreaElement>(null);
  const target = useRef<Target | null>(null);
  const known = [...new Set([...categories, ...(category ? [category] : [])])].sort();

  const insert = (keyword: string) => {
    const t = target.current?.el.isConnected ? target.current : mainBox.current && { el: mainBox.current, set: (content: string) => setMain((p) => ({ ...p, content })) };
    if (!t) return;
    const { value, selectionStart: from, selectionEnd: to } = t.el;
    if (value.length - (to - from) + keyword.length > MAX_TEXT) return;
    t.set(value.slice(0, from) + keyword + value.slice(to));
    requestAnimationFrame(() => {
      t.el.focus();
      t.el.setSelectionRange(from + keyword.length, from + keyword.length);
    });
  };
  const build = async (): Promise<QuickMessageInput> => {
    const ids = async (files: PickedFile[]) => {
      const out: string[] = [];
      for (const f of files) out.push((f.id ??= (await api.uploadQuick(f.file!, f.type)).id));
      return out;
    };
    const parts = [];
    for (const c of children) parts.push({ content: c.content.trim(), attachmentIds: await ids(c.files) });
    return {
      title: title.trim(),
      shortcut: shortcut || null,
      category: category.trim() || null,
      background,
      color,
      position: message?.position,
      content: main.content.trim(),
      attachmentIds: await ids(main.files),
      children: parts,
      enabled: message?.enabled ?? true,
      textFirst,
      // As it was when opened: someone else's save since is not undone (409).
      version: message?.version,
    };
  };
  const empty = (p: Part) => !p.content.trim() && p.files.length === 0;
  // Only the text of the part as it is when applied: a keyword inserted after picking a picture, without typing
  // again, kept the part as it was at the last key press and dropped the picture.
  const textBox = (part: Part, update: (change: (p: Part) => Part) => void, placeholder: string, ref?: React.Ref<HTMLTextAreaElement>) => {
    const setText = (content: string) => update((p) => ({ ...p, content }));
    return (
      <textarea
        ref={ref}
        value={part.content}
        maxLength={MAX_TEXT}
        rows={5}
        placeholder={placeholder}
        onFocus={(e) => {
          target.current = { el: e.currentTarget, set: setText };
        }}
        onChange={(e) => {
          target.current = { el: e.currentTarget, set: setText };
          setText(e.target.value);
        }}
        className={TEXTAREA}
      />
    );
  };

  return (
    <FormDialog
      {...dialog}
      wide
      title={message ? "Sửa tin nhắn nhanh" : "Thêm tin nhắn nhanh"}
      failed={dialog.failed ?? notice}
      onSubmit={() => {
        if ([main, ...children].some(empty)) return setNotice("Tin nhắn và mỗi tin nhắn con cần có nội dung, ảnh hoặc file.");
        setNotice(null);
        onSave(build);
      }}
    >
      <div className="grid grid-cols-[1fr_280px] gap-x-2.5 gap-y-4">
        <input
          required
          pattern=".*\S.*"
          maxLength={MAX_TITLE}
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          placeholder="Tiêu đề"
          className={cn(INPUT, "h-[42px] placeholder:text-slate-400")}
        />
        <div className="grid grid-cols-2 gap-2.5">
          <Swatch label="Màu nền" value={background} onChange={setBackground} />
          <Swatch label="Màu chữ" value={color} onChange={setColor} />
        </div>

        <div className="flex gap-2.5">
          <label
            title="Chữ không dấu, số, - hoặc _. Trong ô chat gõ / và phím tắt để chọn nhanh."
            className="flex h-[42px] flex-1 items-center rounded border border-slate-300 px-3 focus-within:border-[#0d7bff]"
          >
            <span className={cn("whitespace-nowrap", shortcut ? "text-zinc-900" : "text-slate-400")}>Phím tắt: /</span>
            <input
              value={shortcut}
              maxLength={20}
              onChange={(e) => setShortcut(e.target.value.toLowerCase().replace(/[^0-9a-z_-]/g, ""))}
              className="h-full min-w-0 flex-1 outline-none"
            />
          </label>
          {newCategory === null ? (
            <span className="relative flex-1">
              <select
                value={category}
                onChange={(e) => setCategory(e.target.value)}
                className={cn(INPUT, "h-[42px] appearance-none pr-9", !category && "text-slate-400")}
              >
                <option value="">Danh mục</option>
                {known.map((c) => (
                  <option key={c} value={c} className="text-zinc-900">
                    {c}
                  </option>
                ))}
              </select>
              <ChevronDown className="pointer-events-none absolute top-3 right-3 size-4 text-slate-600" />
            </span>
          ) : (
            <input
              autoFocus
              value={newCategory}
              maxLength={MAX_CATEGORY}
              placeholder="Tên danh mục mới"
              onChange={(e) => setNewCategory(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  e.currentTarget.blur();
                } else if (e.key === "Escape") {
                  e.preventDefault(); // the dialog stays
                  setNewCategory(null);
                }
              }}
              onBlur={() => {
                if (newCategory.trim()) setCategory(newCategory.trim());
                setNewCategory(null);
              }}
              className={cn(INPUT, "h-[42px] flex-1")}
            />
          )}
          <button
            type="button"
            title="Thêm danh mục"
            onClick={() => setNewCategory("")}
            className="flex size-[42px] shrink-0 items-center justify-center rounded border border-[#0d7bff] text-[#0d7bff] hover:bg-blue-50"
          >
            <Plus className="size-4" />
          </button>
        </div>
        <Floating label="Ưu tiên gửi" className="px-0">
          <select
            value={textFirst ? "text" : "images"}
            onChange={(e) => setTextFirst(e.target.value === "text")}
            className="h-full w-full appearance-none bg-transparent pr-9 pl-3 outline-none"
          >
            <option value="images">Gửi ảnh trước, gửi chữ sau</option>
            <option value="text">Gửi chữ trước, gửi ảnh sau</option>
          </select>
          <ChevronDown className="pointer-events-none absolute top-3 right-3 size-4 text-slate-600" />
        </Floating>

        {textBox(main, setMain, "Nội dung tin nhắn 1", mainBox)}
        <div>
          <div className="mb-2.5 font-medium">Chèn từ khóa</div>
          <div className="flex flex-wrap gap-2.5">
            {QUICK_KEYWORDS.map((k) => (
              <button
                key={k}
                type="button"
                // Keeps the caret in the text box.
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => insert(k)}
                title={
                  k === "{STAFF_NAME}"
                    ? "Tên nhân viên (chưa có đăng nhập: \"Nhân viên\")"
                    : k === "{FULL_NAME}"
                      ? "Tên khách hàng"
                      : "Chọn ngẫu nhiên một trong các từ, cách nhau bởi |"
                }
                className="h-9 rounded border border-[#1d5e8c] px-3 text-xs text-[#1d5e8c] hover:bg-blue-50"
              >
                {k}
              </button>
            ))}
          </div>
        </div>
      </div>

      <Attach kind="image" files={main.files} onChange={(files) => setMain((p) => ({ ...p, files }))} onNotice={setNotice} />
      <Attach kind="file" files={main.files} onChange={(files) => setMain((p) => ({ ...p, files }))} onNotice={setNotice} />

      {/* Vpage: Messenger only, for quick messages without a shortcut. The POC has no Facebook channel. */}
      {SHOW_REQUEST_INFO && (
      <div className="flex items-center gap-3" title="Tính năng của Facebook Messenger (theo hướng dẫn Vpage). POC chưa có kênh Facebook.">
        <span role="switch" aria-checked="false" aria-disabled="true" className="inline-flex h-5 w-9 cursor-not-allowed items-center rounded-full bg-slate-300 p-0.5">
          <span className="size-4 rounded-full bg-slate-500" />
        </span>
        <span className="text-slate-500">Gửi kèm yêu cầu khách hàng chia sẻ</span>
        <Floating label="Thông tin yêu cầu" gray className="w-[280px] px-0">
          <select disabled className="h-full w-full cursor-not-allowed appearance-none bg-transparent pr-9 pl-3 text-slate-500">
            <option>Số điện thoại</option>
            <option>Số điện thoại và địa chỉ giao hàng</option>
          </select>
          <ChevronDown className="pointer-events-none absolute top-3 right-3 size-4 text-slate-500" />
        </Floating>
        <a
          href="https://vpage.manual.nhanh.vn/cai-dat/tin-nhan-nhanh"
          target="_blank"
          rel="noreferrer"
          className="flex items-center gap-1.5 font-medium text-[#0d7bff] hover:underline"
        >
          <BookOpen className="size-4" />
          Xem hướng dẫn
        </a>
      </div>
      )}

      <div className="flex items-center justify-between">
        <span className="font-medium">Tin nhắn con</span>
        <button
          type="button"
          disabled={children.length >= MAX_CHILDREN}
          title={children.length >= MAX_CHILDREN ? `Tối đa ${MAX_CHILDREN} tin nhắn con` : "Gửi ngay sau tin nhắn chính, theo thứ tự"}
          onClick={() => setChildren([...children, { content: "", files: [] }])}
          className="flex h-9 items-center gap-2 rounded border border-[#0d7bff] px-3.5 text-[13px] text-[#0d7bff] hover:bg-blue-50 disabled:opacity-50"
        >
          <Plus className="size-4" />
          Thêm tin nhắn con
        </button>
      </div>
      {children.map((c, i) => {
        const update = (change: (p: Part) => Part) => setChildren((all) => all.map((x, k) => (k === i ? change(x) : x)));
        return (
          <div key={i} className="space-y-3 rounded border border-slate-200 p-3">
            <div className="flex items-center justify-between">
              <span className="text-slate-600">Tin nhắn con {i + 1}</span>
              <button
                type="button"
                onClick={() => setChildren(children.filter((_, k) => k !== i))}
                title="Bỏ tin nhắn con này"
                className="text-slate-500 hover:text-red-600"
              >
                <Trash2 className="size-4" />
              </button>
            </div>
            {textBox(c, update, `Nội dung tin nhắn ${i + 2}`)}
            <div className="flex flex-wrap gap-8">
              <Attach kind="image" files={c.files} onChange={(files) => update((p) => ({ ...p, files }))} onNotice={setNotice} />
              <Attach kind="file" files={c.files} onChange={(files) => update((p) => ({ ...p, files }))} onNotice={setNotice} />
            </div>
          </div>
        );
      })}
    </FormDialog>
  );
}

/** Pictures and files of a message and of its children. */
export function AttachmentsDialog({ message, onClose }: { message: QuickMessage; onClose: () => void }) {
  const parts = [{ title: "Tin nhắn", attachments: message.attachments }, ...message.children.map((c, i) => ({ title: `Tin nhắn con ${i + 1}`, attachments: c.attachments }))];
  return (
    <Dialog title={`Tệp đính kèm: ${message.title}`} wide onClose={onClose}>
      <div className="space-y-4 p-5">
        {parts
          .filter((p) => p.attachments.length > 0)
          .map((p) => (
            <div key={p.title}>
              <div className="mb-2 font-medium">{p.title}</div>
              <div className="flex flex-wrap gap-2.5">
                {p.attachments.map((a) => (
                  <Tile key={a.id} shared={{ key: a.id, sentAt: message.createdAt, item: { type: "attachment", attachment: a } }} />
                ))}
              </div>
            </div>
          ))}
      </div>
    </Dialog>
  );
}

/** Reads the file first, and says what is wrong in it before anything is stored. */
export function ImportDialog({
  taken,
  onTemplate,
  onSave,
  ...dialog
}: DialogProps & { taken: Set<string>; onTemplate: () => void; onSave: (items: QuickMessageInput[]) => void }) {
  const [rows, setRows] = useState<SheetRow[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const errors = rows?.flatMap((r) => (r.error ? [`Dòng ${r.line}: ${r.error}`] : [])) ?? [];
  const items = rows?.flatMap((r) => (r.input ? [r.input] : [])) ?? [];
  const clash = items.map((i) => i.shortcut).filter((s): s is string => !!s && taken.has(s));
  return (
    <FormDialog
      {...dialog}
      title="Import Excel"
      submit={items.length > 0 ? `Nhập ${items.length} tin nhắn` : "Nhập"}
      failed={dialog.failed ?? problem}
      onSubmit={() => {
        if (!rows || items.length === 0) return setProblem("Hãy chọn file có tin nhắn.");
        if (errors.length > 0) return setProblem("Hãy sửa các dòng lỗi trong file rồi chọn lại.");
        if (clash.length > 0) return setProblem(`Phím tắt đã có trong nhóm: ${clash.map((s) => `/${s}`).join(", ")}.`);
        onSave(items);
      }}
    >
      <p>
        Dùng{" "}
        <button type="button" onClick={onTemplate} className="text-[#0d7bff] hover:underline">
          file mẫu
        </button>{" "}
        hoặc file đã xuất. Cần cột Tiêu đề và Tin nhắn; các cột khác có thể bỏ trống. Ảnh và file đính kèm thì thêm sau, khi sửa từng tin.
      </p>
      <input
        type="file"
        accept=".xlsx"
        onChange={async (e) => {
          const file = e.target.files?.[0];
          setRows(null);
          setProblem(null);
          if (!file) return;
          try {
            setRows(fromSheet(await readXlsx(file)));
          } catch {
            setProblem("Không đọc được file này. Hãy lưu lại dưới dạng .xlsx rồi thử lại.");
          }
        }}
        className="block"
      />
      {rows && (
        <div className="space-y-1">
          <p>
            Đọc được {items.length} tin nhắn{errors.length > 0 && `, ${errors.length} dòng lỗi`}.
          </p>
          {errors.slice(0, 8).map((e) => (
            <p key={e} className="text-red-600">
              {e}
            </p>
          ))}
          {errors.length > 8 && <p className="text-red-600">… và {errors.length - 8} dòng khác.</p>}
        </div>
      )}
    </FormDialog>
  );
}
