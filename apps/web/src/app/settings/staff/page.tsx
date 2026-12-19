"use client";

import { SettingsShell } from "@/components/settings/SettingsShell";
import { StaffSettings } from "@/components/settings/StaffSettings";

export default function StaffSettingsPage() {
  return (
    <SettingsShell page="/settings/staff" title="Nhân viên">
      <StaffSettings />
    </SettingsShell>
  );
}
