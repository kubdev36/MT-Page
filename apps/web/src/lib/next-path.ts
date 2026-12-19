/**
 * Where to go after signing in, from `?next=` of the login page (ADR-027).
 * Only a path of this site: `?next=https://elsewhere` or `//elsewhere` would send the person away.
 * Resolved the way the browser will resolve it, so tricks like `/%09/elsewhere` (the browser drops the tab
 * and reads `//elsewhere`) or `/\elsewhere` count as another site too.
 */
export function nextPath(search: string, origin: string) {
  const next = new URLSearchParams(search).get("next");
  if (!next?.startsWith("/")) return "/";
  try {
    const url = new URL(next, origin);
    return url.origin === origin ? url.pathname + url.search + url.hash : "/";
  } catch {
    return "/";
  }
}

/** The login page, to come back to `here` (path + query) afterwards. */
export function loginUrl(here: string) {
  return here === "/" ? "/login" : `/login?next=${encodeURIComponent(here)}`;
}
