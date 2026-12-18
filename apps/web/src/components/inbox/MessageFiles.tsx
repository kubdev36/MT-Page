import { Download, File as FileIcon, Loader2 } from "lucide-react";
import { useState } from "react";
import { type AttachmentDto, fileStatus, mediaUrl } from "@/lib/api";
import { clockTime, fileSize } from "@/lib/format";
import { cn } from "@/lib/utils";

const PROBLEMS = {
  waiting: "File đang được tải về, thử lại sau vài giây.",
  gone: "Không lấy được file này từ nền tảng.",
  error: "Không tải được file, thử lại.",
};

/** `sentAt`: shown in the last card. */
export function MessageFiles({ files, inbound, sentAt }: { files: AttachmentDto[]; inbound: boolean; sentAt: string }) {
  return files.map((f, i) => <FileCard key={i} file={f} inbound={inbound} time={i === files.length - 1 ? clockTime(sentAt) : null} />);
}

/** `open` saves the file, or sets `problem`. */
export function useFile(file: AttachmentDto) {
  const [checking, setChecking] = useState(false);
  const [problem, setProblem] = useState<keyof typeof PROBLEMS | null>(null);
  const name = file.name ?? "file";

  const open = async () => {
    if (checking) return;
    if (file.localUrl) return save(file.localUrl, name);
    // Asked first: a link to a file that is not there yet would save the error answer under the file's name.
    setChecking(true);
    const status = await fileStatus(file.id);
    setChecking(false);
    setProblem(status === "ready" ? null : status);
    if (status === "ready") save(mediaUrl(file.id), name);
  };
  return { name, checking, problem: problem && PROBLEMS[problem], open };
}

function FileCard({ file, inbound, time }: { file: AttachmentDto; inbound: boolean; time: string | null }) {
  const { name, checking, problem, open } = useFile(file);

  return (
    <div
      className={cn(
        "w-80 max-w-full rounded-lg border px-3 pt-3 pb-2 shadow-sm",
        inbound ? "border-slate-200 bg-white" : "border-[#c5dcfb] bg-[#e5efff]",
      )}
    >
      <button onClick={open} title={`Tải về ${name}`} className="group/file flex w-full items-end gap-3 text-left">
        <FileBadge name={name} />
        <span className="min-w-0 flex-1 self-center">
          {/* The middle gives way, so the end of a long name stays visible. */}
          <span className="flex text-[15px] leading-5 font-semibold text-slate-800">
            <span className="truncate">{name.slice(0, -TAIL)}</span>
            <span className="shrink-0 whitespace-pre">{name.slice(-TAIL)}</span>
          </span>
          <span className="mt-1 block text-[13px] leading-4 text-slate-500">
            {file.size != null ? fileSize(file.size) : "Chưa rõ dung lượng"}
          </span>
        </span>
        <span className="flex size-7 shrink-0 items-center justify-center rounded border border-slate-300 bg-white text-slate-700 transition group-hover/file:border-[#0068ff] group-hover/file:text-[#0068ff]">
          {checking ? <Loader2 className="size-4 animate-spin" /> : <Download className="size-4" />}
        </span>
      </button>
      {problem && <p className="mt-2 text-xs text-red-600">{problem}</p>}
      {time && <div className="mt-2 text-xs leading-4 text-slate-500">{time}</div>}
    </div>
  );
}

/** A sheet with a folded corner, with the letter and colour people know from their office programs. */
export function FileBadge({ name }: { name: string }) {
  const extension = extensionOf(name);
  const [, color, label] = TYPES.find(([types]) => types.includes(extension)) ?? [[], "text-slate-500", extension];
  return (
    <span className={cn("relative flex h-12 w-10 shrink-0 items-center justify-center", color)}>
      <svg viewBox="0 0 40 48" className="absolute inset-0 size-full" aria-hidden>
        <path d="M5 0h22l13 13v30a5 5 0 0 1-5 5H5a5 5 0 0 1-5-5V5a5 5 0 0 1 5-5z" fill="currentColor" />
        <path d="M27 0l13 13H31a4 4 0 0 1-4-4z" fill="#fff" fillOpacity=".45" />
      </svg>
      {label ? (
        <span className={cn("relative mt-3 leading-none font-bold text-white", label.length === 1 ? "text-xl" : "text-[11px]")}>{label}</span>
      ) : (
        <FileIcon className="relative mt-3 size-4 text-white" />
      )}
    </span>
  );
}

/** Extensions, colour, letter. */
const TYPES: [string[], string, string][] = [
  [["DOC", "DOCX"], "text-[#2f7cf6]", "W"],
  [["XLS", "XLSX"], "text-[#1f9d57]", "X"],
  [["PPT", "PPTX"], "text-[#f0692e]", "P"],
  [["PDF"], "text-[#ef4444]", "PDF"],
  [["CSV"], "text-[#1f9d57]", "CSV"],
  [["ZIP", "RAR", "7Z"], "text-[#f5a623]", "ZIP"],
];

const TAIL = 9;

/** "" when there is none, or it is too long to be one. */
function extensionOf(name: string) {
  const extension = name.includes(".") ? name.split(".").at(-1)!.toUpperCase() : "";
  return extension.length <= 4 ? extension : "";
}

function save(url: string, name: string) {
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  link.click();
}
