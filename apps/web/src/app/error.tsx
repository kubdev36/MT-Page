"use client";

import { Crashed } from "@/components/Crashed";

/** Any screen under the root layout that throws while drawing (Next.js error.js): the inbox, settings, reports. */
export default function ErrorPage({ error, retry }: { error: unknown; retry: () => void }) {
  return <Crashed error={error} retry={retry} />;
}
