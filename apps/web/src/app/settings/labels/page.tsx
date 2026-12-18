"use client";

import { LabelSettings } from "@/components/settings/LabelSettings";
import { SettingsShell } from "@/components/settings/SettingsShell";

export default function LabelSettingsPage() {
  return (
    <SettingsShell page="/settings/labels" title="Nhãn hội thoại">
      <LabelSettings />
    </SettingsShell>
  );
}
