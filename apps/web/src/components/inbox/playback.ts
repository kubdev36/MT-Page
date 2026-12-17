import { useEffect, useState } from "react";
import { fileStatus } from "@/lib/api";

/** The message arrives before the worker has copied the video or voice: asks until it has, or never will. */
export function useMediaStatus(id: string) {
  const [status, setStatus] = useState<"waiting" | "ready" | "gone">("waiting");
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    let current = true;
    const ask = async (attempt: number) => {
      const answer = await fileStatus(id);
      if (!current) return;
      if (answer === "ready" || answer === "gone") setStatus(answer);
      else timer = setTimeout(() => ask(attempt + 1), Math.min(30_000, 1000 * 2 ** attempt));
    };
    ask(0);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [id]);
  return status;
}

/** One at a time, videos and voice messages together. */
export function pauseOthers(playing: HTMLMediaElement) {
  for (const other of document.querySelectorAll<HTMLMediaElement>("video, audio")) if (other !== playing) other.pause();
}
