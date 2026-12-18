import { api, type AttachmentDto, FILE_EXTENSIONS, IMAGE_TYPES, MAX_ATTACHMENTS, MAX_FILE_BYTES, MAX_IMAGE_BYTES, mediaUrl } from "./api";

/**
 * A picture or file to send or save. `file`: picked on this computer, `url` its object URL. `from`: of a quick message,
 * copied on the server for each use. `id` once uploaded or copied: a retry does it again only without one.
 */
export type PickedFile = { type: "image" | "file"; name: string; size: number | null; url: string; file?: File; from?: string; id?: string };

export const PICKABLE = [...IMAGE_TYPES, ...FILE_EXTENSIONS].join(",");

/** `null` = not accepted. The API also checks the content. */
function attachmentType(file: File): PickedFile["type"] | null {
  if (IMAGE_TYPES.includes(file.type)) return file.size <= MAX_IMAGE_BYTES ? "image" : null;
  const known = FILE_EXTENSIONS.some((e) => file.name.toLowerCase().endsWith(e));
  return known && file.size > 0 && file.size <= MAX_FILE_BYTES ? "file" : null;
}

/** Images first, as the bubble shows them: the text then goes with the first one. */
const imagesFirst = (all: PickedFile[]) => [...all.filter((f) => f.type === "image"), ...all.filter((f) => f.type === "file")];

/** Adds those that can be used; `notice` tells why others are missing. */
export function addPicked(picked: PickedFile[], files: File[]): { picked: PickedFile[]; notice: string | null } {
  const typed = files.map((file) => ({ file, type: attachmentType(file) }));
  const usable = typed.filter((f): f is { file: File; type: PickedFile["type"] } => f.type !== null);
  const added = usable.slice(0, MAX_ATTACHMENTS - picked.length);
  const all = [...picked, ...added.map(({ file, type }) => ({ file, type, name: file.name, size: file.size, url: URL.createObjectURL(file) }))];
  return {
    picked: imagesFirst(all),
    notice:
      usable.length < files.length
        ? "Chỉ nhận ảnh JPEG, PNG, GIF, WebP (tối đa 10 MB) và file PDF, DOC, DOCX, CSV (tối đa 5 MB)."
        : added.length < usable.length
          ? `Mỗi lần được tối đa ${MAX_ATTACHMENTS} ảnh và file.`
          : null,
  };
}

/** Pictures and files already on the server, as picked ones: `copy` = of a quick message, to be copied for a reply. */
export function fromServer(attachments: AttachmentDto[], copy: boolean): PickedFile[] {
  return imagesFirst(
    attachments
      .filter((a) => a.type === "image" || a.type === "file")
      .map((a) => ({
        type: a.type as PickedFile["type"],
        name: a.name ?? "ảnh",
        size: a.size ?? null,
        url: mediaUrl(a.id),
        ...(copy ? { from: a.id } : { id: a.id }),
      })),
  );
}

/** Its id in this conversation: uploaded, or copied from a quick message. Once. */
export async function uploaded(conversationId: number, f: PickedFile): Promise<string> {
  f.id ??= (f.from ? await api.copyMedia(conversationId, f.from) : await api.upload(conversationId, f.file!, f.type)).id;
  return f.id;
}

/** Only an object URL needs it. */
export const release = (f: PickedFile) => f.file && URL.revokeObjectURL(f.url);
