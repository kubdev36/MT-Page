import type { Metadata } from "next";
import "./globals.css";
import { Providers } from "./providers";

export const metadata: Metadata = { title: "MTMPage POC", icons: { icon: "/img/icon.svg" } };

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="vi">
      <body className="bg-white text-sm text-zinc-900 antialiased">
        <Providers>{children}</Providers>
      </body>
    </html>
  );
}
