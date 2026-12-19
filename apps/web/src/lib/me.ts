import { useQuery } from "@tanstack/react-query";
import { api } from "./api";

/** The person signed in (ADR-027). */
export function useMe() {
  const { data } = useQuery({
    queryKey: ["me"],
    queryFn: api.me,
    staleTime: Infinity,
    retry: false,
  });
  return data;
}

/** Whether the person signed in has this right (Phân quyền). True while not known yet: the API checks anyway. */
export function useCan(right: string) {
  const me = useMe();
  return !me || me.rights.includes(right);
}
