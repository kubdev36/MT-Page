import type { NextConfig } from "next";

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
  poweredByHeader: false,
  // REST goes through Next (same origin, no CORS). WebSocket connects to the API directly.
  async rewrites() {
    return [{ source: "/api/:path*", destination: `${API}/:path*` }];
  },
  async headers() {
    return [{ source: "/:path*", headers: SECURITY_HEADERS }];
  },
};

export default nextConfig;
