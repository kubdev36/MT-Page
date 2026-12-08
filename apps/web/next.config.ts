import type { NextConfig } from "next";

const API = process.env.MTM_API_URL ?? "http://127.0.0.1:3001";

const nextConfig: NextConfig = {
  // REST goes through Next (same origin, no CORS). WebSocket connects to the API directly.
  async rewrites() {
    return [{ source: "/api/:path*", destination: `${API}/:path*` }];
  },
};

export default nextConfig;
