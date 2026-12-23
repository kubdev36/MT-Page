"use client";

import { LoginHistory } from "@/components/settings/LoginHistory";
import { SettingsShell } from "@/components/settings/SettingsShell";

export default function LoginHistoryPage() {
  return (
    <SettingsShell page="/settings/login-history" title="Lịch sử đăng nhập/đăng xuất">
      <LoginHistory />
    </SettingsShell>
  );
}
