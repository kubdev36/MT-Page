// Draws a small street map around each store of stores.json, into apps/web/public/stores/<code of its map link>.svg.
//   node scripts/get-store-maps.mjs               ask OpenStreetMap's Overpass service for the streets, then draw
//   node scripts/get-store-maps.mjs --data <file> draw again from a saved answer (--save <file> saves one)
// Run it when a store is added or moves; the app only reads the pictures. The data is OpenStreetMap's (ODbL), so the
// card must keep its "© OpenStreetMap" line.
import { mkdir, readFile, writeFile } from "node:fs/promises";

const stores = JSON.parse(await readFile(new URL("../apps/web/src/lib/stores.json", import.meta.url), "utf8"));
const pictures = new URL("../apps/web/public/stores/", import.meta.url);
const option = (name) => (process.argv.includes(name) ? process.argv[process.argv.indexOf(name) + 1] : undefined);

// The picture, in CSS pixels. The store is at PIN, where the card draws its pin.
const W = 288;
const H = 144;
const PIN = { x: W / 2, y: 86 };
const PX_PER_METER = 0.66;

async function ask() {
  const query = stores
    .map((s) => {
      const box = [s.latitude - 0.0013, s.longitude - 0.0028, s.latitude + 0.0015, s.longitude + 0.0028];
      const way = `way(${box.map((v) => v.toFixed(5)).join(",")})`;
      return ["highway", "building", "natural=water", "waterway", "leisure", 'landuse~"grass|forest|cemetery"']
        .map((tag) => `${way}[${tag}];`)
        .join("");
    })
    .join("");
  // The service is shared and often full: wait longer after each refusal.
  for (let wait = 5_000; wait <= 320_000; wait *= 2) {
    const answer = await fetch("https://overpass-api.de/api/interpreter", {
      method: "POST",
      headers: { "User-Agent": "store-map-script/1.0" },
      body: new URLSearchParams({ data: `[out:json][timeout:90];(${query});out tags geom;` }),
    });
    if (answer.ok) return answer.text();
    console.log(`HTTP ${answer.status}, trying again in ${wait / 1000} s`);
    await new Promise((done) => setTimeout(done, wait));
  }
  throw new Error("the map service is not available now");
}

const raw = option("--data") ? await readFile(option("--data"), "utf8") : await ask();
if (option("--save")) await writeFile(option("--save"), raw);
const ways = JSON.parse(raw).elements.filter((e) => e.geometry);

const escape = (text) => text.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);
const path = (points) => "M" + points.map((p) => `${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join("L");

// Width of each kind of road, and whether it is a main one.
const ROADS = {
  trunk: [13, 1], primary: [12, 1], secondary: [10, 1], tertiary: [8, 0], residential: [6, 0], unclassified: [6, 0],
  living_street: [5, 0], pedestrian: [5, 0], service: [3.5, 0],
};

function draw(store) {
  const perDegree = 111_320 * PX_PER_METER;
  const toPixels = ({ lat, lon }) => ({
    x: PIN.x + (lon - store.longitude) * perDegree * Math.cos((store.latitude * Math.PI) / 180),
    y: PIN.y - (lat - store.latitude) * perDegree,
  });
  const shapes = ways
    .map((w) => ({ tags: w.tags, points: w.geometry.map(toPixels) }))
    .filter(({ points }) => {
      const x = points.map((p) => p.x);
      const y = points.map((p) => p.y);
      return Math.max(...x) > -10 && Math.min(...x) < W + 10 && Math.max(...y) > -10 && Math.min(...y) < H + 10;
    });

  const areas = (test) => shapes.filter((s) => !s.tags.highway && test(s.tags)).map((s) => path(s.points) + "Z").join("");
  const parks = areas((t) => /^(park|garden|pitch|playground)$/.test(t.leisure) || /grass|forest|cemetery/.test(t.landuse));
  const water = areas((t) => t.natural === "water");
  const rivers = shapes.filter((s) => /river|canal|stream/.test(s.tags.waterway));
  const buildings = areas((t) => t.building);
  const roads = shapes
    .map((s) => ({ ...s, road: ROADS[s.tags.highway?.replace("_link", "")] }))
    .filter((s) => s.road)
    .sort((a, b) => a.road[0] - b.road[0]);
  const lines = (main, extra, colour) =>
    roads
      .filter((r) => r.road[1] === main)
      .map((r) => `<path d="${path(r.points)}" stroke="${colour}" stroke-width="${r.road[0] + extra}"/>`)
      .join("");

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}">
<!-- Map data © OpenStreetMap contributors, ODbL: https://www.openstreetmap.org/copyright -->
<rect width="${W}" height="${H}" fill="#f3f4f1"/>
<path d="${parks || "M0 0"}" fill="#cfebc6"/>
<path d="${water || "M0 0"}" fill="#a8d8f5"/>
<g fill="none" stroke="#a8d8f5" stroke-linejoin="round">${rivers
    .map((r) => `<path d="${path(r.points)}" stroke-width="${r.tags.waterway === "stream" ? 4 : 16}"/>`)
    .join("")}</g>
<path d="${buildings || "M0 0"}" fill="#e6e7e3" stroke="#dadcd7" stroke-width=".6"/>
<g fill="none" stroke-linecap="round" stroke-linejoin="round">${lines(0, 1.4, "#d5d8dc")}${lines(0, 0, "#fff")}${lines(1, 1.6, "#eec25f")}${lines(1, 0, "#ffe49a")}</g>
<g font-family="Segoe UI,Roboto,Arial,sans-serif" font-weight="600" fill="#57606a" stroke="#fff" stroke-width="2.6" stroke-linejoin="round" paint-order="stroke" text-anchor="middle">${names(roads, store)}</g>
</svg>
`;
}

/**
 * The names of the store's own road and of the widest others, each once, on a straight part of the road and clear of
 * the pin and of each other.
 */
function names(roads, store) {
  // The pin, and the "© OpenStreetMap" line in the corner.
  const taken = [
    { x: PIN.x, y: PIN.y - 28, r: 16 },
    { x: PIN.x, y: PIN.y - 5, r: 5 },
    ...[8, 24, 40, 56, 72].map((x) => ({ x: W - x, y: H - 6, r: 12 })),
  ];
  const done = new Set();
  const labels = [];
  const own = (r) => Number(Boolean(r.tags.name) && store.address.includes(r.tags.name));
  for (const { tags, points, road } of joined(roads).toReversed().sort((a, b) => own(b) - own(a))) {
    const name = tags.name?.replace(/^Đường (?!\d|[Ss]ố)/, "");
    if (!name || done.has(name) || /^(Hẻm|Hem|Ngã|Vòng)/.test(name) || road[0] < 5 || labels.length === 4) continue;
    for (const size of road[1] ? [9.5, 8] : [8]) {
      const half = (name.length * size * 0.56) / 2;
      // Walk along the road and take the first place where the name fits.
      for (let i = 0; i < points.length - 1 && !done.has(name); i++) {
        for (let j = points.length - 1; j > i && !done.has(name); j--) {
          const [a, b] = [points[i], points[j]];
          const length = Math.hypot(b.x - a.x, b.y - a.y);
          if (length < half * 1.6) break;
          const [ux, uy] = [(b.x - a.x) / length, (b.y - a.y) / length];
          const bent = points.slice(i, j).some((p) => Math.abs((p.x - a.x) * uy - (p.y - a.y) * ux) > 2.5);
          if (bent) continue;
          for (let t = Math.min(half, length / 2); t <= Math.max(length - half, length / 2); t += 6) {
            const [x, y] = [a.x + ux * t, a.y + uy * t];
            const spots = [-1, -0.5, 0, 0.5, 1].map((k) => ({ x: x + ux * half * k, y: y + uy * half * k, r: 5 }));
            const inside = spots.every((p) => p.x > 4 && p.x < W - 4 && p.y > 4 && p.y < H - 4);
            if (!inside || spots.some((p) => taken.some((o) => Math.hypot(o.x - p.x, o.y - p.y) < o.r + p.r))) continue;
            let angle = (Math.atan2(uy, ux) * 180) / Math.PI;
            if (angle > 90) angle -= 180;
            if (angle <= -90) angle += 180;
            taken.push(...spots);
            done.add(name);
            labels.push(
              `<text transform="translate(${x.toFixed(1)} ${y.toFixed(1)}) rotate(${angle.toFixed(1)})" dy=".35em" font-size="${size}">${escape(name)}</text>`,
            );
            break;
          }
        }
      }
    }
  }
  return labels.join("");
}

/** OpenStreetMap cuts a road at each junction: joins the pieces with the same name again, so that a name has room. */
function joined(roads) {
  const same = (p, q) => Math.hypot(p.x - q.x, p.y - q.y) < 0.1;
  const whole = [];
  for (const piece of roads.filter((r) => r.tags.name)) {
    let { points } = piece;
    for (let i = whole.length - 1; i >= 0; i--) {
      const other = whole[i];
      if (other.tags.name !== piece.tags.name) continue;
      const [start, end] = [other.points[0], other.points.at(-1)];
      if (same(end, points[0])) points = [...other.points, ...points.slice(1)];
      else if (same(points.at(-1), start)) points = [...points, ...other.points.slice(1)];
      else if (same(start, points[0])) points = [...points.toReversed(), ...other.points.slice(1)];
      else if (same(end, points.at(-1))) points = [...other.points, ...points.toReversed().slice(1)];
      else continue;
      whole.splice(i, 1);
    }
    whole.push({ ...piece, points });
  }
  return whole;
}

await mkdir(pictures, { recursive: true });
for (const store of stores) await writeFile(new URL(`${store.map.split("/").pop()}.svg`, pictures), draw(store));
console.log(`${stores.length} maps`);
