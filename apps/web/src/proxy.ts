import { type NextRequest, NextResponse } from "next/server";

/**
 * Without the login cookie, pages go to /login first (ADR-027). Only for convenience: the API checks
 * the session on every request, and answers 401 to an old or forged cookie.
 */
export function proxy(request: NextRequest) {
  if (request.cookies.has("mtm_session")) return NextResponse.next();
  const login = new URL("/login", request.url);
  const back = request.nextUrl.pathname + request.nextUrl.search;
  if (back !== "/") login.searchParams.set("next", back);
  return NextResponse.redirect(login);
}

export const config = {
  // Not the API (it answers 401 itself), the login page, Next's own files and the files in public/.
  matcher: ["/((?!api/|login|_next/|.*\\.[a-z0-9]+$).*)"],
};
