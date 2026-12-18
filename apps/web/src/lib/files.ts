import { FILE_EXTENSIONS, IMAGE_TYPES, MAX_ATTACHMENTS, MAX_FILE_BYTES, MAX_IMAGE_BYTES } from "./api";

/** `url` = object URL of the file, for the preview. `id` once uploaded. */
export type PickedFile = { file: File; type: "image" | "file"; url: string; id?: string };

export const PICKABLE = [...IMAGE_TYPES, ...FILE_EXTENSIONS].join(",");

/** `null` = not accepted. The API also checks the content. */
function attachmentType(file: File): PickedFile["type"] | null {
  if (IMAGE_TYPES.includes(file.type)) return file.size <= MAX_IMAGE_BYTES ? "image" : null;
  const known = FILE_EXTENSIONS.some((e) => file.name.toLowerCase().endsWith(e));
  return known && file.size > 0 && file.size <= MAX_FILE_BYTES ? "file" : null;
}

/** Adds those that can be used; `notice` tells why others are missing. */
export function addPicked(picked: PickedFile[], files: File[]): { picked: PickedFile[]; notice: string | null } {
  const typed = files.map((file) => ({ file, type: attachmentType(file) }));
  const usable = typed.filter((f): f is { file: File; type: PickedFile["type"] } => f.type !== null);
  const added = usable.slice(0, MAX_ATTACHMENTS - picked.length);
  const all = [...picked, ...added.map((f) => ({ ...f, url: URL.createObjectURL(f.file) }))];
  return {
    // Images first, as the bubble shows them: the text then goes with the first one.
    picked: [...all.filter((f) => f.type === "image"), ...all.filter((f) => f.type === "file")],
    notice:
      usable.length < files.length
        ? "Chỉ nhận ảnh JPEG, PNG, GIF, WebP (tối đa 10 MB) và file PDF, DOC, DOCX, CSV (tối đa 5 MB)."
        : added.length < usable.length
          ? `Mỗi lần được tối đa ${MAX_ATTACHMENTS} ảnh và file.`
          : null,
  };
}
