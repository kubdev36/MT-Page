// What each platform takes in a reply, so that the composer refuses a picture, a file or a sticker before it is sent,
// not after (the worker's adapters refuse the same: worker/src/channels). Always within what the API takes.

import { FILE_EXTENSIONS, IMAGE_TYPES, MAX_FILE_BYTES, MAX_IMAGE_BYTES } from "./api.ts";
import type { Platform } from "./pages.ts";

export type SendRules = {
  /** The platform, in what the agent reads. */
  name: string;
  imageTypes: string[];
  imageMaxBytes: number;
  fileExtensions: string[];
  fileMaxBytes: number;
  /** Zalo's stickers, of the picker. */
  stickers: boolean;
};

const MB = 1024 * 1024;

/** The API's own limits: notes, quick messages, and a page whose platform is not known yet. */
export const SERVER_RULES: SendRules = {
  name: "MTMPage",
  imageTypes: IMAGE_TYPES,
  imageMaxBytes: MAX_IMAGE_BYTES,
  fileExtensions: FILE_EXTENSIONS,
  fileMaxBytes: MAX_FILE_BYTES,
  stickers: true,
};

/** Zalo OA: JPG and PNG up to 1 MB (zalo_oa/api.rs). */
const ZALO: SendRules = { ...SERVER_RULES, name: "Zalo", imageTypes: ["image/jpeg", "image/png"], imageMaxBytes: 1 * MB };

/** Messenger: JPG, PNG, GIF up to 8 MB; files up to 25 MB, so the API's 5 MB is the limit. No sticker by id. */
const MESSENGER: SendRules = {
  ...SERVER_RULES,
  name: "Messenger",
  imageTypes: ["image/jpeg", "image/png", "image/gif"],
  imageMaxBytes: 8 * MB,
  stickers: false,
};

export function rulesOf(platform: Platform | null | undefined): SendRules {
  switch (platform) {
    case "zalo_oa":
    case "zalo_personal":
      return ZALO;
    case "facebook":
      return MESSENGER;
    default:
      return SERVER_RULES;
  }
}

/** "JPEG, PNG" from the types. */
const imageNames = (r: SendRules) => r.imageTypes.map((t) => t.replace("image/", "").toUpperCase().replace("JPEG", "JPG")).join(", ");
const fileNames = (r: SendRules) => r.fileExtensions.map((e) => e.slice(1).toUpperCase()).join(", ");
const mb = (bytes: number) => `${Math.round(bytes / MB)} MB`;

/** What the rules take, for a notice or a tooltip. */
export const imagesTaken = (r: SendRules) => `ảnh ${imageNames(r)} (tối đa ${mb(r.imageMaxBytes)})`;
export const filesTaken = (r: SendRules) => `file ${fileNames(r)} (tối đa ${mb(r.fileMaxBytes)})`;

/** `null` = not taken. The API also checks the content. */
export function kindOf(file: { type: string; name: string; size: number }, r: SendRules): "image" | "file" | null {
  if (file.type.startsWith("image/") && !r.fileExtensions.some((e) => file.name.toLowerCase().endsWith(e))) {
    return r.imageTypes.includes(file.type) && file.size > 0 && file.size <= r.imageMaxBytes ? "image" : null;
  }
  const known = r.fileExtensions.some((e) => file.name.toLowerCase().endsWith(e));
  return known && file.size > 0 && file.size <= r.fileMaxBytes ? "file" : null;
}

/** Why some files picked were left out. */
export function refusedNotice(r: SendRules): string {
  const who = r === SERVER_RULES ? "Chỉ nhận" : `${r.name} chỉ nhận`;
  return `${who} ${imagesTaken(r)} và ${filesTaken(r)}.`;
}

/**
 * Pictures and files already chosen (of a quick message, or picked for another conversation's draft) that the
 * platform would refuse; what is not known of them (the size of a stored picture) is left to the worker. `null`: none.
 */
export function outOfRules(
  files: { type: "image" | "file"; name: string; size: number | null; mime?: string }[],
  r: SendRules,
): string | null {
  const bad = files.find((f) => {
    const max = f.type === "image" ? r.imageMaxBytes : r.fileMaxBytes;
    if (f.size !== null && f.size > max) return true;
    return f.type === "image" && f.mime !== undefined && !r.imageTypes.includes(f.mime);
  });
  if (!bad) return null;
  return `${r.name} không nhận "${bad.name}": chỉ nhận ${bad.type === "image" ? imagesTaken(r) : filesTaken(r)}.`;
}
