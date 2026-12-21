# syntax=docker/dockerfile:1
# Image of the web app, built from the root of the repo:
#   docker build -f apps/web/Dockerfile -t mtm-web .
# What the browser and the server are built with is fixed at build time (Next writes it into the build):
#   MTM_API_URL          where Next sends /api/* (the API as the web container reaches it)
#   NEXT_PUBLIC_WS_URL   where the browser opens the socket; a path like /ws = the page's own host (nginx)
#   NEXT_PUBLIC_CHANNELS the channels (Zalo OAs) the inbox shows
#   STICKERS             false = do not download the sticker pictures (the build then needs no internet)

FROM node:24-slim AS build
WORKDIR /app
RUN corepack enable
# Dependencies first: they are built again only when a package.json or the lockfile changes.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY apps/web/package.json apps/web/
RUN --mount=type=cache,target=/root/.local/share/pnpm/store \
    pnpm install --frozen-lockfile --filter mtm-web
# The sticker pictures before the code: downloaded again only when the list or the script changes, not on every
# change of the app (the whole source would make this layer new each time).
COPY apps/web/src/lib/stickers.json apps/web/src/lib/
COPY scripts/get-stickers.mjs scripts/
ARG STICKERS=true
RUN if [ "$STICKERS" = "true" ]; then node scripts/get-stickers.mjs; fi
COPY apps/web/ apps/web/
ARG MTM_API_URL=http://api:3001
ARG NEXT_PUBLIC_WS_URL=/ws
ARG NEXT_PUBLIC_CHANNELS=oa-test-001,oa-test-002,oa-test-003
ENV MTM_API_URL=$MTM_API_URL NEXT_PUBLIC_WS_URL=$NEXT_PUBLIC_WS_URL NEXT_PUBLIC_CHANNELS=$NEXT_PUBLIC_CHANNELS \
    NEXT_TELEMETRY_DISABLED=1
RUN pnpm --filter mtm-web build

# Only the standalone server and the files it serves: no pnpm, no source, no build tools.
FROM node:24-slim AS web
WORKDIR /app
ENV NODE_ENV=production NEXT_TELEMETRY_DISABLED=1 HOSTNAME=0.0.0.0 PORT=3000
COPY --from=build --chown=node:node /app/apps/web/.next/standalone ./
COPY --from=build --chown=node:node /app/apps/web/public ./apps/web/public
COPY --from=build --chown=node:node /app/apps/web/.next/static ./apps/web/.next/static
USER node
EXPOSE 3000
HEALTHCHECK --interval=10s --timeout=3s --start-period=15s \
    CMD node -e "fetch('http://127.0.0.1:3000/login').then(r => process.exit(r.ok ? 0 : 1), () => process.exit(1))"
CMD ["node", "apps/web/server.js"]
