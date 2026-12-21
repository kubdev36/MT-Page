// Pictures of the stickers agents can send, into apps/web/public/stickers (not in git: they are Zalo's).
//   node scripts/get-stickers.mjs             download the missing pictures of the packs in stickers.json
//   node scripts/get-stickers.mjs --popular 10   first write stickers.json again, with Zalo's 10 most popular packs
// The list comes from the calls Zalo's own sticker page makes. They are not documented and may change, so the app
// never uses them: it only needs stickers.json and the pictures.
import { existsSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";

const SITE = "https://stickers.zaloapp.com";
const list = new URL("../apps/web/src/lib/stickers.json", import.meta.url);
const pictures = new URL("../apps/web/public/stickers/", import.meta.url);
const ID = /^[0-9a-f]{20}$/;

// Hundreds of pictures, one after another: a network error or a 5xx on one of them is tried again, a few times,
// so that it does not fail a whole image build. A 4xx is not: asking again would not change it.
async function get(url, tries = 4) {
  for (let attempt = 1; ; attempt++) {
    try {
      const answer = await fetch(url, { signal: AbortSignal.timeout(30_000) });
      if (answer.ok) return answer;
      if (answer.status < 500 || attempt >= tries) throw new Error(`${url}: HTTP ${answer.status}`, { cause: "final" });
    } catch (e) {
      if (e.cause === "final" || attempt >= tries) throw e;
    }
    await new Promise((done) => setTimeout(done, 1000 * 2 ** attempt));
  }
}

const at = process.argv.indexOf("--popular");
if (at > 0) {
  const { value } = await (await get(`${SITE}/sticker`)).json();
  const packs = [];
  for (const { id, name } of value.popular.slice(0, Number(process.argv[at + 1]))) {
    const { value: stickers } = await (await get(`${SITE}/cate-stickers?cid=${id}`)).json();
    if (!stickers.length || !stickers.every((s) => ID.test(s.id))) throw new Error(`unexpected list for "${name}"`);
    packs.push({ id, name, stickers: stickers.map((s) => ({ id: s.id, url: s.url })) });
  }
  await writeFile(list, JSON.stringify(packs, null, 1) + "\n");
}

const packs = JSON.parse(await readFile(list, "utf8"));
await mkdir(pictures, { recursive: true });
let added = 0;
for (const { id, url } of packs.flatMap((p) => p.stickers)) {
  const file = new URL(`${id}.png`, pictures);
  if (existsSync(file)) continue;
  const bytes = Buffer.from(await (await get(url)).arrayBuffer());
  if (bytes.toString("latin1", 1, 4) !== "PNG") throw new Error(`${url} is not a PNG`);
  await writeFile(file, bytes);
  added++;
}
console.log(`${packs.length} packs, ${packs.flatMap((p) => p.stickers).length} stickers, ${added} pictures downloaded`);
