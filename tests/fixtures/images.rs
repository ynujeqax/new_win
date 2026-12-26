// A single red RGBA pixel at half opacity, with no color profile.
pub const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 16, 73, 68, 65, 84, 120, 1, 1, 5, 0, 250, 255, 0, 255, 0, 0,
    128, 4, 129, 1, 128, 25, 47, 133, 176, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

// Same RGBA pixel. sRGB intent 0, 11811 pixels/metre on each axis (300 ppi).
pub fn tagged_png() -> Vec<u8> {
    let mut bytes = PNG[..33].to_vec();
    bytes.extend([0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233]);
    bytes.extend([
        0, 0, 0, 9, 112, 72, 89, 115, 0, 0, 46, 35, 0, 0, 46, 35, 1, 120, 165, 63, 118,
    ]);
    bytes.extend_from_slice(&PNG[33..]);
    bytes
}

// 24×16 baseline JPEG. Six 8×8 blocks of increasing gray, with an optional
// little-endian APP1 orientation. DC increments of 16 with quantizer 8,
// code 0 + amplitude 10000 + EOB 0 for each block, then 6 padding bits.
pub fn jpeg(orientation: Option<u16>) -> Vec<u8> {
    let mut bytes = vec![255, 216];
    if let Some(value) = orientation {
        bytes.extend(b"\xff\xe1\0\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0");
        bytes.extend(value.to_le_bytes());
        bytes.extend([0; 6]);
    }
    bytes.extend([255, 219, 0, 67, 0]);
    bytes.extend([8; 64]);
    bytes.extend([255, 192, 0, 11, 8, 0, 16, 0, 24, 1, 1, 17, 0]);
    for (table, symbol) in [(0, 5), (16, 0)] {
        bytes.extend([255, 196, 0, 20, table, 1]);
        bytes.extend([0; 15]);
        bytes.push(symbol);
    }
    bytes.extend([
        255, 218, 0, 8, 1, 1, 0, 0, 63, 0, 64, 129, 2, 4, 8, 63, 255, 217,
    ]);
    bytes
}

// A moving GIF without compression: codes of 8 bits, and a new table before
// they would need 9. A picture has its place, its colour from the table of
// clear, red, green and blue, its time in hundredths and what happens after it.
pub fn gif((w, h): (u8, u8), parts: &[([u8; 4], u8, u8, u8)]) -> Vec<u8> {
    let mut bytes = b"GIF89a".to_vec();
    bytes.extend([w, 0, h, 0, 0xf6, 0, 0]);
    bytes.extend([0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]);
    bytes.extend([0; (128 - 4) * 3]);
    for &([x, y, w, h], colour, time, after) in parts {
        bytes.extend([0x21, 0xf9, 4, after << 2 | 1, time, 0, 0, 0]);
        bytes.extend([0x2c, x, 0, y, 0, w, 0, h, 0, 0, 7]);
        for row in vec![colour; usize::from(w) * usize::from(h)].chunks(100) {
            bytes.extend([row.len() as u8 + 1, 128]);
            bytes.extend(row);
        }
        bytes.extend([1, 129, 0]);
    }
    bytes.push(0x3b);
    bytes
}
