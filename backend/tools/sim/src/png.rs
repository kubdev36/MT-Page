//! Generated test images: a PNG whose colours and bytes depend on its name, so a mixed-up image is visible
//! to the eye and to a checksum. Uncompressed deflate blocks, to need no image crate.

const W: usize = 240;
const H: usize = 180;
/// Side of a sticker, as in the URLs Zalo sends.
const STICKER: usize = 130;

fn hash(name: &str) -> [u8; 8] {
    let fnv = |h: u64, b: u8| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    name.bytes().fold(0xcbf2_9ce4_8422_2325, fnv).to_le_bytes()
}

pub fn image(name: &str) -> Vec<u8> {
    let [r, g, b, stripe, ..] = hash(name);
    let stripe = 12 + usize::from(stripe % 24);
    let mut raw = Vec::with_capacity(H * (1 + 3 * W));
    for y in 0..H {
        raw.push(0); // filter: none
        for x in 0..W {
            let light = if ((x + y) / stripe) % 2 == 0 { 0 } else { 70 };
            let shade = |c: u8| (c / 2 + 40).saturating_add(light + (y * 40 / H) as u8);
            raw.extend([shade(r), shade(g), shade(b)]);
        }
    }
    encode(W, H, 2, &raw)
}

/// A smiling face on a transparent background.
pub fn sticker(name: &str) -> Vec<u8> {
    let [r, g, b, ..] = hash(name).map(|c| 150 + c % 100);
    let mut raw = Vec::with_capacity(STICKER * (1 + 4 * STICKER));
    for y in 0..STICKER {
        raw.push(0); // filter: none
        for x in 0..STICKER {
            // From the centre, the face having radius 1.
            let scale = |v: usize| (v as f64 + 0.5) / (STICKER as f64 / 2.0) - 1.0;
            let (x, y) = (scale(x) * 1.05, scale(y) * 1.05);
            let eye = (x.abs() - 0.35).hypot(y + 0.25) < 0.12;
            let mouth = y > 0.15 && (0.48..0.6).contains(&x.hypot(y));
            raw.extend(match x.hypot(y) {
                d if d > 1.0 => [0; 4],
                d if d > 0.93 || eye || mouth => [60, 45, 40, 255],
                _ => [r, g, b, 255],
            });
        }
    }
    encode(STICKER, STICKER, 6, &raw)
}

/// `colour`: the PNG colour type, 2 = RGB, 6 = RGBA. `raw`: rows, each after its filter byte.
fn encode(width: usize, height: usize, colour: u8, raw: &[u8]) -> Vec<u8> {
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    while let Some(block) = blocks.next() {
        let len = block.len() as u16;
        zlib.push(u8::from(blocks.peek().is_none()));
        zlib.extend(len.to_le_bytes());
        zlib.extend((!len).to_le_bytes());
        zlib.extend(block);
    }
    let (mut a, mut b2) = (1u32, 0u32);
    for &v in raw {
        a = (a + u32::from(v)) % 65_521;
        b2 = (b2 + a) % 65_521;
    }
    zlib.extend(((b2 << 16) | a).to_be_bytes());

    let mut header = Vec::new();
    header.extend((width as u32).to_be_bytes());
    header.extend((height as u32).to_be_bytes());
    header.extend([8, colour, 0, 0, 0]); // 8 bits per channel
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, data) in [(b"IHDR", &header), (b"IDAT", &zlib), (b"IEND", &Vec::new())] {
        png.extend((data.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend(kind);
        png.extend(data);
        let crc = crc32(&png[start..]);
        png.extend(crc.to_be_bytes());
    }
    png
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &b| {
        (0..8).fold(crc ^ u32::from(b), |c, _| {
            if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_per_name_and_valid_crc() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(image("a.png"), image("a.png"));
        assert_ne!(image("a.png"), image("b.png"));
        assert_eq!(sticker("1"), sticker("1"));
        assert_ne!(sticker("1"), sticker("2"));
    }
}
