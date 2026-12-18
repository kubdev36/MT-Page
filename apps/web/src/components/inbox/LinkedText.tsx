import { LINKS } from "@/lib/shared";

/** Web addresses become links. http(s) only: the text comes from customers. */
export function LinkedText({ text }: { text: string }) {
  return text.split(LINKS).map((part, i) =>
    i % 2 === 0 ? (
      part
    ) : (
      <a key={i} href={part} target="_blank" rel="noreferrer" className="text-[#0068ff] hover:underline">
        {part}
      </a>
    ),
  );
}
