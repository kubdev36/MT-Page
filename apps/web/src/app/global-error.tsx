"use client";

import "./globals.css";
import { Crashed } from "@/components/Crashed";

/** The root layout itself failed (the providers): this replaces it, so it brings its own document and styles. */
export default function GlobalError({ error, retry }: { error: unknown; retry: () => void }) {
  return (
    <html lang="vi">
      <body className="bg-white text-sm text-zinc-900 antialiased">
        <title>MTMPage: lỗi</title>
        <Crashed error={error} retry={retry} />
      </body>
    </html>
  );
}
