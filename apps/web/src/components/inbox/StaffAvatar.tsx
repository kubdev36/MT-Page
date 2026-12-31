import { UserRound } from "lucide-react";
import type { Person } from "@/lib/api";
import { avatarColor, initials } from "@/lib/format";
import { cn } from "@/lib/utils";

/** A staff member as a round picture: there are no photos yet, so their initials, one colour per account. */
export function StaffAvatar({ person, id, size, hint, mine }: { person: Person | undefined; id: number | null | undefined; size: number; hint: string; mine?: boolean }) {
  const name = person?.displayName ?? (id != null ? `Nhân viên #${id}` : "Nhân viên");
  return (
    <span
      title={`${hint}: ${name}`}
      className={cn(
        "flex shrink-0 items-center justify-center rounded-full font-semibold text-white ring-2",
        mine ? "ring-[#3b6fcf]" : "ring-white",
        person ? avatarColor(String(person.id)) : "bg-slate-400",
      )}
      style={{ width: size, height: size, fontSize: size * 0.4 }}
    >
      {person ? initials(name) : <UserRound style={{ width: size * 0.55, height: size * 0.55 }} />}
    </span>
  );
}
