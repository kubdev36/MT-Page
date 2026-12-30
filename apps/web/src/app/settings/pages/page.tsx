"use client";

import { ConnectZalo, PageConnections } from "@/components/settings/PageConnections";
import { SettingsShell } from "@/components/settings/SettingsShell";

export default function PagesSettingsPage() {
  return (
    <SettingsShell page="/settings/pages" title="Danh sách pages" actions={<ConnectZalo />}>
      <PageConnections />
    </SettingsShell>
  );
}
