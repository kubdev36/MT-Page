"use client";

import { QuickSettings } from "@/components/settings/QuickSettings";
import { SettingsShell } from "@/components/settings/SettingsShell";

export default function QuickSettingsPage() {
  return (
    <SettingsShell page="/settings/quick-messages" title="Cài đặt tin nhắn nhanh">
      <QuickSettings />
    </SettingsShell>
  );
}
