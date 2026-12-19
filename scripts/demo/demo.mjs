// Conversations for a demo. Run through scripts\demo.ps1, which sets up a database of its own for them.
//   node demo.mjs accounts <mtm-api.exe>        the accounts of the demo (ACCOUNTS below), left as they are if there
//   node demo.mjs files                        serve assets/ to the worker, as a platform serves customers' files
//   node demo.mjs seed                         the conversations below, spread over the last two days
//   node demo.mjs say "<customer>" "<text>" [file in assets/]
//   node demo.mjs rush [count]                 many customers write at once
import { execFileSync } from "node:child_process";
import { createReadStream, existsSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { basename, dirname, extname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const web = join(here, "../../apps/web");
const API = process.env.MTM_API ?? "http://127.0.0.1:3001";
const DB = process.env.MTM_DB ?? "mtmpage";
const FILES_PORT = 3003;
const FILES = `http://127.0.0.1:${FILES_PORT}`;
const stores = JSON.parse(readFileSync(join(web, "src/lib/stores.json"), "utf8"));
const stickers = JSON.parse(readFileSync(join(web, "src/lib/stickers.json"), "utf8"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Sign in with these (ADR-027). Demo only: the passwords are in this file.
const ACCOUNTS = [
  ["lan", "Trần Ngọc Lan", "demo-2026"],
  ["minh", "Lê Quang Minh", "demo-2026"],
];

// Same text as storeText in apps/web/src/lib/stores.ts, so that the inbox shows it as a card.
const storeText = (s) => `Minh Tuấn Mobile - ${s.address}\nGiờ mở cửa: ${s.hours}, tất cả các ngày\nChỉ đường: ${s.map}`;

const image = (name) => ({ type: "image", url: `${FILES}/${name}` });
const sticker = (pack, n) => stickers[pack].stickers[n].id;

// c = customer, a = agent; the number = minutes ago. `quote` = index of the quoted step. `unread` = how many of the
// customer's last messages nobody has opened yet.
const CONVERSATIONS = [
  { who: "Nguyễn Thu Hà", channel: 1, unread: 2, steps: [
    { c: 58, text: "Shop ơi còn iPhone 18 Pro 256GB không ạ?" },
    { a: 56, text: "Dạ chào chị Hà, bên em còn màu Đen và màu Cam ạ. Chị thích màu nào ạ?" },
    { c: 54, text: "Mình thích màu cam. Có ốp lưng đi kèm không shop?" },
    { a: 52, text: "Dạ ốp bên em có 4 màu này ạ", file: "op-lung.jpg" },
    { c: 4, text: "Cho mình lấy máy màu cam với ốp màu đen nha", quote: 3 },
    { c: 3, text: "Chiều nay mình ghé lấy luôn được không?" },
  ] },
  { who: "Trần Minh Khoa", channel: 1, unread: 3, steps: [
    { c: 12, text: "Shop ơi máy mình tự nhiên bị sọc màn hình" },
    { c: 11, attach: [image("man-hinh-soc.jpg")] },
    { c: 10, attach: [{ type: "video", url: `${FILES}/man-hinh-nhay.mp4`, thumbnail: `${FILES}/man-hinh-soc.jpg` }] },
  ] },
  { who: "Lê Thị Mai", channel: 2, unread: 1, steps: [
    { c: 95, text: "Mình muốn thu cũ iPhone 15 Pro lên đời 18 Pro" },
    { a: 93, text: "Dạ được ạ. Chị gửi giúp em ảnh tình trạng pin và mặt lưng máy nhé" },
    { c: 90, text: "Đây bạn", attach: [image("tinh-trang-pin.jpg"), image("mat-lung.jpg")] },
    { a: 87, text: "Dạ máy bị nứt nhẹ ở góc phải không chị?", quote: 2 },
    { c: 21, text: "Đúng rồi, bị rớt một lần. Thu được bao nhiêu vậy shop?", quote: 3 },
  ] },
  { who: "Phạm Quốc Bảo", channel: 1, unread: 1, steps: [
    { c: 33, text: "Mình đang lái xe nên nói cho nhanh nha" },
    { c: 32, attach: [{ type: "audio", url: "http://127.0.0.1:3002/voices/demo" }] },
  ] },
  { who: "Đỗ Ngọc Anh", channel: 1, steps: [
    { c: 130, text: "Cửa hàng nào gần mình nhất vậy shop?" },
    { c: 129, attach: [{ type: "location", coordinates: { latitude: 10.7886, longitude: 106.6917 } }] },
    { a: 126, text: storeText(stores[0]) },
    { a: 125, text: "Dạ chi nhánh này gần chị nhất ạ, cách khoảng 5 phút đi xe" },
    { c: 122, attach: [{ type: "sticker", file: sticker(0, 1) }] },
  ] },
  { who: "Công ty ABC - Anh Tuấn", channel: 3, steps: [
    { c: 205, text: "Chào shop, bên mình cần mua máy cho nhân viên, nhờ báo giá giúp" },
    { c: 204, attach: [{ type: "file", name: "Danh sách cần mua.pdf", url: `${FILES}/danh-sach-can-mua.pdf` }] },
    { a: 180, text: "Dạ em gửi anh báo giá ạ. Đơn từ 10 máy bên em giao tận nơi", file: "bao-gia.pdf", name: "Báo giá.pdf" },
    { c: 172, text: "Ok em, anh trình sếp rồi báo lại nhé" },
  ] },
  { who: "Vũ Hoàng Long", channel: 2, steps: [
    { c: 260, text: "Máy này trả góp 0% được không shop?",
      attach: [{ type: "link", url: "https://minhtuanmobile.com/iphone-18-pro/", description: "iPhone 18 Pro | Minh Tuấn Mobile" }] },
    { a: 257, text: "Dạ được anh ạ, anh chỉ cần CCCD, duyệt hồ sơ khoảng 15 phút" },
    { c: 255, text: "Nghe ổn đó. Cuối tuần mình qua làm hồ sơ" },
    { a: 254, text: "Dạ em chờ anh ạ", },
  ] },
  { who: "Bùi Thanh Tâm", channel: 1, steps: [
    { c: 330, text: "Đơn của mình giao tới đâu rồi shop?" },
    { a: 327, text: "Dạ đơn của chị đang trên đường giao, khoảng 16h chiều nay tới ạ" },
    { c: 325, text: "Cảm ơn shop nhiều nha" },
    { a: 324, sticker: sticker(0, 4) },
  ] },
  { who: "Hoàng Gia Huy", channel: 3, steps: [
    { c: 1500, text: "AirPods mình bị mất một bên, có bán lẻ từng bên không shop?" },
    { a: 1495, text: "Dạ bên em có nhận đặt tai lẻ ạ, anh đang dùng dòng nào ạ?" },
    { c: 1488, text: "AirPods Pro 2" },
    { a: 1484, text: "Dạ em kiểm tra kho rồi nhắn lại anh trong hôm nay nhé" },
  ] },
  { who: "Ngô Phương Linh", channel: 1, steps: [
    { c: 1620, text: "Dán màn hình cho iPad Air bên mình có làm không ạ?" },
    { a: 1617, text: "Dạ có ạ, chị ghé cửa hàng dán khoảng 20 phút là xong" },
    { c: 1615, text: "Shop mở cửa tới mấy giờ?" },
    { a: 1614, text: "Dạ bên em mở cửa từ 8h đến 22h tất cả các ngày ạ" },
  ] },
  { who: "Đặng Văn Phúc", channel: 2, steps: [
    { c: 2700, text: "Bảo hành máy mua hồi tháng 3 còn không shop?" },
    { a: 2690, text: "Dạ còn ạ, máy được bảo hành 12 tháng. Anh mang máy tới cửa hàng nào cũng được" },
    { c: 2688, text: "Ok shop" },
  ] },
];

// name, shortcut, background, text colour. The conversations in `on` have it.
const LABELS = [
  ["NH ANDROID", "1", "#bef264", "#14532d"],
  ["KHÁCH PHÁ", "2", "#f43f5e", "#ffffff"],
  ["HẾT HÀNG", "3", "#2dd4bf", "#ffffff"],
  ["NH IPHONE NEW", "4", "#dc2626", "#ffffff", ["Nguyễn Thu Hà", "Vũ Hoàng Long"]],
  ["NH MÁY CŨ", "5", "#d9f99d", "#14532d", ["Lê Thị Mai"]],
  ["NH SAM SUNG", "6", "#fef08a", "#713f12"],
  ["NH ÂM THANH", "7", "#f472b6", "#ffffff", ["Hoàng Gia Huy"]],
  ["NON IPHONE NEW", "8", "#6ee7b7", "#134e4a"],
  ["NH PHỤ KIỆN", "9", "#a7f3d0", "#064e3b", ["Ngô Phương Linh"]],
  ["NH GIA DỤNG", "G", "#65a30d", "#ffffff"],
  ["Macbook Neo", "M", "#14b8a6", "#ffffff"],
  ["NH SỬA CHỮA", "S", "#f472b6", "#fef9c3", ["Trần Minh Khoa"]],
  ["NH ICT", null, "#fda4af", "#4c0519"],
  ["ĐÃ TẠO ĐƠN", "D", "#059669", "#ffffff", ["Bùi Thanh Tâm"]],
  ["HOÀN CỌC", "H", "#fb7185", "#ffffff"],
  ["18 SR LIKE NEW", null, "#34d399", "#ffffff"],
  ["MÁY CŨ KHÔNG THU", null, "#78716c", "#ffffff"],
  ["KHÁCH TC- ĐM", "T", "#fb923c", "#ffffff", ["Vũ Hoàng Long"]],
  ["KHÁCH CHẤT LƯỢNG", "Q", "#fb923c", "#ffffff", ["Công ty ABC - Anh Tuấn"]],
  ["KHÁCH TIỀM NĂNG", "K", "#f97316", "#ffffff", ["Nguyễn Thu Hà"]],
  ["KHÁCH CHỐT ĐƠN", "C", "#fb923c", "#ffffff"],
  ["KHÁCH ĐẶT HẸN", "E", "#fdba74", "#ffffff"],
];

let n = 0;
// The API answers only a signed-in person; webhooks are open, the rest is done as the first account.
let cookie;
const signIn = async () => {
  const [username, , password] = ACCOUNTS[0];
  const res = await fetch(`${API}/auth/login`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ username, password }) });
  if (!res.ok) throw new Error(`sign in as ${username}: ${res.status} (run "accounts" first)`);
  return res.headers.getSetCookie().find((c) => c.startsWith("mtm_session=")).split(";")[0];
};
// 503 = busy, safe to repeat: every message has its own id.
const request = async (path, init = {}) => {
  if (!path.startsWith("/webhooks/")) {
    cookie ??= await signIn();
    init = { ...init, headers: { ...init.headers, Cookie: cookie } };
  }
  for (let attempt = 1; ; attempt++) {
    const res = await fetch(API + path, init);
    if (res.ok) return res.json();
    if (res.status !== 503 || attempt === 5) throw new Error(`${path}: ${res.status} ${await res.text()}`);
    await sleep(500);
  }
};
const get = (path) => request(path);
const post = (path, body, type = "application/json") =>
  request(path, { method: "POST", headers: { "Content-Type": type }, body: type === "application/json" ? JSON.stringify(body) : body });
const channelId = (c) => `oa-test-00${c}`;
const until = async (what, check, seconds = 40) => {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(300)) {
    const found = await check();
    if (found) return found;
  }
  throw new Error(`timed out: ${what}`);
};

async function customer(who, channel, at, text = "", attachments = [], quote) {
  const id = `demo-${Date.now()}-${String(n++).padStart(3, "0")}`;
  // The customer's stickers have Zalo's pictures, like those we send.
  const ready = attachments.map(({ file, ...a }) => (file ? { ...a, url: `${FILES}/stickers/${file}.png` } : a));
  await post("/webhooks/mock", {
    platform: "mock", channelId: channelId(channel), messageId: id, senderId: who, conversationId: who, content: text,
    sentAt: at.toISOString(), ...(ready.length > 0 && { attachments: ready }), ...(quote && { quoteMessageId: quote }),
  });
  return id;
}

async function conversation(who) {
  let cursor = "";
  do {
    const page = await get(`/conversations?limit=100${cursor}`);
    const found = page.items.find((c) => c.externalConversationId === who && c.id > 0);
    if (found) return found;
    cursor = page.nextCursor ? `&cursor=${encodeURIComponent(page.nextCursor)}` : "";
  } while (cursor);
}
const message = async (conversationId, externalId, ready = () => true) =>
  (await get(`/conversations/${conversationId}/messages?limit=100`)).items.find((m) => m.externalMessageId === externalId && m.id && ready(m));

async function play({ who, channel, steps }) {
  const sent = [];
  let c;
  for (const s of steps) {
    const minutes = s.c ?? s.a;
    const at = new Date(Date.now() - minutes * 60_000);
    const quoted = s.quote === undefined ? undefined : sent[s.quote];
    if (s.c !== undefined) {
      const id = await customer(who, channel, at, s.text, s.attach, quoted?.platformId);
      c ??= await until(`${who} in the list`, () => conversation(who));
      sent.push({ ...(await until(id, () => message(c.id, id))), platformId: id, at });
    } else {
      const media = s.file && (await post(`/conversations/${c.id}/media?type=${extname(s.file) === ".pdf" ? "file" : "image"}&name=${encodeURIComponent(s.name ?? s.file)}`,
        readFileSync(join(here, "assets", s.file)), "application/octet-stream"));
      const clientMessageId = `demo-${Date.now()}-${n++}`;
      await post(`/conversations/${c.id}/messages`, {
        clientMessageId, content: s.text ?? "", ...(media && { attachmentIds: [media.id] }), ...(s.sticker && { stickerId: s.sticker }),
        ...(quoted && { quoteMessageId: quoted.id }),
      });
      const m = await until(`reply to ${who}`, () => message(c.id, `out-${clientMessageId}`, (m) => m.delivery?.status === "sent"));
      sent.push({ ...m, platformId: m.delivery.providerMessageId, at, reply: true });
    }
  }
  return sent;
}

const psql = (sql) =>
  execFileSync("docker", ["exec", "-i", "mtmpage_poc_pg", "psql", "-U", "poc", "-d", DB, "-v", "ON_ERROR_STOP=1", "-tAq"], { input: sql, encoding: "utf8" }).trim();

const put = (path, body) =>
  request(path, { method: "PUT", ...(body && { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }) });

async function labels(conversationOf) {
  const group = "MINH TUẤN MOBILE";
  const { id } = await post("/label-groups", { name: group });
  await put(`/label-groups/${id}`, { name: group, channels: [1, 2, 3].map(channelId) });
  for (const [name, shortcut, background, color, on = []] of LABELS) {
    const label = await post(`/label-groups/${id}/labels`, { name, shortcut, background, color, enabled: true });
    for (const who of on) await put(`/conversations/${conversationOf(who)}/labels/${label.id}`);
  }
  await post("/label-groups", { name: "Nhóm mới" });
}

async function seed() {
  // It rewrites times directly in the tables.
  if (!DB.includes("demo")) throw new Error(`refusing to seed "${DB}": not a demo database`);
  const all = await Promise.all(CONVERSATIONS.map(async (c) => ({ ...c, sent: await play(c) })));
  const replies = all.flatMap((c) => c.sent.filter((m) => m.reply));
  const waiting = `SELECT (SELECT count(*) FROM media WHERE status = 'pending') + ${replies.length}
    - (SELECT count(*) FROM messages WHERE message_receipts_of(channel_id, provider_message_id, provider_part_ids) ->> 'seenAt' IS NOT NULL AND direction = 'outbound')`;
  await until("files copied and replies seen", () => psql(waiting) === "0", 60);
  // The API stamps a reply with the current time: move each to its place in the conversation.
  const rows = replies.map((m) => `(${m.id}, '${m.at.toISOString()}'::timestamptz)`).join(",");
  const unread = all.filter((c) => c.unread).map((c) => `(${c.sent[0].conversationId}, ${c.unread})`).join(",");
  psql(`BEGIN;
    CREATE TEMP TABLE moved AS SELECT * FROM (VALUES ${rows}) AS v(id, at);
    UPDATE messages m SET sent_at = at, received_at = at, persisted_at = at, delivered_at = at + interval '1 second' FROM moved WHERE m.id = moved.id;
    UPDATE message_receipts r SET received_at = at + interval '2 seconds', seen_at = at + interval '50 seconds'
      FROM moved JOIN messages m USING (id) WHERE r.channel_id = m.channel_id AND (r.provider_message_id = m.provider_message_id OR r.provider_message_id = ANY (m.provider_part_ids));
    UPDATE conversations c SET last_message_id = l.id, last_message_at = l.sent_at, last_message_external_id = l.external_message_id, unread_count = 0
      FROM (SELECT DISTINCT ON (conversation_id) * FROM messages ORDER BY conversation_id, sent_at DESC, external_message_id DESC) l WHERE l.conversation_id = c.id;
    UPDATE conversations c SET unread_count = v.unread FROM (VALUES ${unread}) AS v(id, unread) WHERE c.id = v.id;
    COMMIT;`);
  await labels((who) => all.find((c) => c.who === who).sent[0].conversationId);
  const failed = psql("SELECT count(*) FROM media WHERE status = 'failed'");
  console.log(`${all.length} conversations, ${all.flatMap((c) => c.sent).length} messages, files not copied: ${failed}`);
}

function files() {
  const types = { ".jpg": "image/jpeg", ".png": "image/png", ".mp4": "video/mp4", ".pdf": "application/pdf" };
  createServer((req, res) => {
    const name = basename(decodeURIComponent(new URL(req.url, FILES).pathname));
    const path = join(req.url.startsWith("/stickers/") ? join(web, "public/stickers") : join(here, "assets"), name);
    if (!existsSync(path) || !types[extname(name)]) return res.writeHead(404).end();
    res.writeHead(200, { "Content-Type": types[extname(name)] });
    createReadStream(path).pipe(res);
  }).listen(FILES_PORT, "127.0.0.1");
}

const [command, ...args] = process.argv.slice(2);
if (command === "accounts" && args.length === 1) {
  for (const [username, name, password] of ACCOUNTS) {
    execFileSync(args[0], ["staff", "add", username, name, "--if-missing"], { env: { ...process.env, MTM_STAFF_PASSWORD: password }, stdio: ["ignore", "ignore", "inherit"] });
  }
  // Lan manages staff (Cài đặt > Nhân viên); Minh is an ordinary agent.
  execFileSync(args[0], ["staff", "role", "lan", "director"], { stdio: ["ignore", "ignore", "inherit"] });
  console.log(`accounts: ${ACCOUNTS.map(([u, , p]) => `${u} / ${p}`).join(", ")}`);
} else if (command === "files") files();
else if (command === "seed") await seed();
else if (command === "say" && args.length >= 2) {
  const [who, text, file] = args;
  const known = CONVERSATIONS.find((c) => c.who === who);
  await customer(who, known?.channel ?? 1, new Date(), text, file ? [image(file)] : []);
  console.log(`${who}: ${text}`);
} else if (command === "rush") {
  const texts = ["Shop ơi còn hàng không ạ?", "Giá hôm nay bao nhiêu vậy shop?", "Cho mình hỏi trả góp với", "Mình qua cửa hàng giờ được không?", "Máy có sẵn màu đen không shop?"];
  const count = Number(args[0] ?? 20);
  await Promise.all(Array.from({ length: count }, (_, i) => customer(`Khách mới ${String(i + 1).padStart(2, "0")}`, 1 + (i % 3), new Date(), texts[i % texts.length])));
  console.log(`${count} messages accepted`);
} else {
  console.error("usage: accounts <mtm-api.exe> | files | seed | say <customer> <text> [file] | rush [count]");
  process.exitCode = 1;
}
