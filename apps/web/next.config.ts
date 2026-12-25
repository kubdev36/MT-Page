import path from "node:path";
import type { NextConfig } from "next";

// Read by `next build` and kept in the build: in the Docker image it is a build argument, not a runtime setting.
const API = process.env.MTM_API_URL ?? "http://127.0.0.1:3001";

/**
 * On every page. The CSP leaves scripts, styles, images and sockets as they are (a policy for scripts needs a
 * nonce on each request); it only stops other sites from framing our pages (clickjacking), plugins, a <base>
 * that moves relative links elsewhere, and forms that post to another site. HSTS is set by the https proxy
 * in front (nginx), which knows whether the site is served over https.
 */
const SECURITY_HEADERS = [
  {
    key: "Content-Security-Policy",
    value: "frame-ancestors 'none'; object-src 'none'; base-uri 'self'; form-action 'self'",
  },
  // For browsers that do not know frame-ancestors.
  { key: "X-Frame-Options", value: "DENY" },
  { key: "X-Content-Type-Options", value: "nosniff" },
  { key: "Referrer-Policy", value: "strict-origin-when-cross-origin" },
  { key: "Permissions-Policy", value: "camera=(), microphone=(), geolocation=(), payment=()" },
];

const nextConfig: NextConfig = {
  // The test stack (scripts/test-stack.ps1) runs a second web app next to the usual one: it builds elsewhere.
  distDir: process.env.MTM_NEXT_DIR ?? ".next",
  poweredByHeader: false,
  // `next build` also writes .next/standalone: a server.js with only the files it needs, for the Docker image
  // (apps/web/Dockerfile). Traced from the root of the monorepo, where pnpm keeps the packages.
  output: "standalone",
  outputFileTracingRoot: path.join(__dirname, "../.."),
  // REST goes through Next (same origin, no CORS). WebSocket connects to the API directly.
  async rewrites() {
    return [{ source: "/api/:path*", destination: `${API}/:path*` }];
  },
  async headers() {
    return [{ source: "/:path*", headers: SECURITY_HEADERS }];
  },
};

export default nextConfig;
