"use client";

import { AssignmentSettings } from "@/components/settings/AssignmentSettings";
import { SettingsShell } from "@/components/settings/SettingsShell";

export default function AssignmentSettingsPage() {
  return (
    <SettingsShell page="/settings/assignment" title="Chia hội thoại cho nhân viên">
      <AssignmentSettings />
    </SettingsShell>
  );
}
