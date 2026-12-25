import { Bot, CreditCard, Image as ImageIcon, MapPin, MessageSquareText, Mic, Paperclip, Smile, SlidersHorizontal, type LucideIcon } from "lucide-react";
import { useRef } from "react";
import { filesTaken, imagesTaken, type SendRules } from "@/lib/send-rules";
import { cn } from "@/lib/utils";

export type ComposerPanel = "stickers" | "stores" | "quick" | null;

const TOOL = "transition hover:text-[#0068ff] disabled:text-slate-300";

/** Under the input: quick messages, pictures, files, stickers, store addresses. */
export function ComposerToolbar({
  panel,
  onPanel,
  disabled,
  onFiles,
  rules,
}: {
  panel: ComposerPanel;
  onPanel: (panel: ComposerPanel) => void;
  disabled: boolean;
  onFiles: (files: File[]) => void;
  /** What the conversation's platform takes. */
  rules: SendRules;
}) {
  const imageInput = useRef<HTMLInputElement>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const toggle = (p: Exclude<ComposerPanel, null>) => onPanel(panel === p ? null : p);
  return (
    <div className="flex h-12 items-center justify-between bg-slate-100 px-3 text-slate-800">
      <SlidersHorizontal className="size-5 text-slate-500" />
      <div className="flex items-center gap-6">
        <button
          data-panel-toggle
          onClick={() => toggle("quick")}
          disabled={disabled}
          title="Tin nhắn nhanh (hoặc gõ / trong ô nhập)"
          className={cn(TOOL, panel === "quick" && "text-[#0068ff]")}
        >
          <MessageSquareText className="size-5" />
        </button>
        <button onClick={() => imageInput.current?.click()} disabled={disabled} title={`Gửi ${imagesTaken(rules)}, hoặc dán ảnh vào ô nhập`} className={TOOL}>
          <ImageIcon className="size-5" />
        </button>
        <button onClick={() => fileInput.current?.click()} disabled={disabled} title={`Gửi ${filesTaken(rules)}`} className={TOOL}>
          <Paperclip className="size-5" />
        </button>
        <button
          data-panel-toggle
          onClick={() => toggle("stickers")}
          disabled={disabled || !rules.stickers}
          title={rules.stickers ? "Gửi sticker" : `${rules.name} không gửi được sticker Zalo`}
          className={cn(TOOL, panel === "stickers" && "text-[#0068ff]")}
        >
          <Smile className="size-5" />
        </button>
        <OutOfScope icon={Bot} title="Trả lời tự động" />
        <OutOfScope icon={CreditCard} title="Thanh toán" />
        <button
          data-panel-toggle
          onClick={() => toggle("stores")}
          disabled={disabled}
          title="Gửi địa chỉ cửa hàng"
          className={cn(TOOL, panel === "stores" && "text-[#0068ff]")}
        >
          <MapPin className="size-5" />
        </button>
        <OutOfScope icon={Mic} title="Ghi âm" />
      </div>
      {[
        { ref: imageInput, accept: rules.imageTypes },
        { ref: fileInput, accept: rules.fileExtensions },
      ].map(({ ref, accept }, i) => (
        <input
          key={i}
          ref={ref}
          type="file"
          accept={accept.join(",")}
          multiple
          hidden
          onChange={(e) => {
            onFiles([...(e.target.files ?? [])]);
            e.target.value = ""; // picking the same file again must fire onChange
          }}
        />
      ))}
    </div>
  );
}

function OutOfScope({ icon: Icon, title }: { icon: LucideIcon; title: string }) {
  return (
    <button disabled title={`${title}: ngoài phạm vi POC`} className="cursor-not-allowed">
      <Icon className="size-5" />
    </button>
  );
}
