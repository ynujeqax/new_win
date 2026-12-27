//! Small sounds and videos without any codec.
#![allow(dead_code)]

fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = name.to_vec();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn list(name: &[u8; 4], kind: &[u8; 4], parts: &[Vec<u8>]) -> Vec<u8> {
    chunk(name, &[kind.as_slice(), &parts.concat()].concat())
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// One channel, 8000 times a second. The second half is louder. Both are far
/// too quiet to hear.
pub fn wav(seconds: u32) -> Vec<u8> {
    let count = seconds * 8000;
    let sound: Vec<u8> = (0..count)
        .flat_map(|n| {
            let loud = if n < count / 2 { 10i16 } else { 60 };
            (if n / 10 % 2 == 0 { loud } else { -loud }).to_le_bytes()
        })
        .collect();
    let mut format = words(&[0x0001_0001, 8000, 16000]);
    format.extend(words(&[0x0010_0002]));
    list(
        b"RIFF",
        b"WAVE",
        &[chunk(b"fmt ", &format), chunk(b"data", &sound)],
    )
}

/// Silence of about a second as MP3, with the given ID3 texts in UTF-16.
pub fn mp3(texts: &[(&[u8; 4], &str)]) -> Vec<u8> {
    album(texts, &[])
}

/// A square picture of one colour as BMP: blue, green, red.
pub fn square(side: u32, colour: [u8; 3]) -> Vec<u8> {
    assert!(side.is_multiple_of(4));
    let size = side * side * 3;
    let mut out = b"BM".to_vec();
    out.extend(words(&[54 + size, 0, 54, 40, side, side, 0x0018_0001]));
    out.extend(words(&[0, size, 0, 0, 0, 0]));
    out.extend(colour.repeat((side * side) as usize));
    out
}

/// The same with a picture of the album, if there is one.
pub fn album(texts: &[(&[u8; 4], &str)], picture: &[u8]) -> Vec<u8> {
    let mut frames = Vec::new();
    if !picture.is_empty() {
        let head = b"\0image/bmp\0\x03\0";
        frames.extend(b"APIC");
        frames.extend(((head.len() + picture.len()) as u32).to_be_bytes());
        frames.extend([0, 0]);
        frames.extend(head);
        frames.extend(picture);
    }
    for (name, text) in texts {
        let mut body = vec![1, 0xff, 0xfe];
        body.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        frames.extend(name.as_slice());
        frames.extend((body.len() as u32).to_be_bytes());
        frames.extend([0, 0]);
        frames.extend(body);
    }
    let size = frames.len() as u32;
    let mut out = b"ID3\x03\0\0".to_vec();
    out.extend([21, 14, 7, 0].map(|shift| (size >> shift & 0x7f) as u8));
    out.extend(frames);
    for _ in 0..40 {
        // 128 kbit/s, 44100 Hz, stereo. A frame of zeros is silent.
        let mut frame = vec![0; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
        out.extend(frame);
    }
    out
}

/// Ten pictures a second. The first half is red, the second one is blue.
pub fn avi(width: u32, height: u32, count: u32) -> Vec<u8> {
    let (red, blue) = ([0, 0, 255], [255, 0, 0]);
    film((width, height), count, [[red; 2], [blue; 2]])
}

/// Both halves of the film with the colours of the upper and the lower part of
/// their pictures: blue, green, red.
pub fn film((width, height): (u32, u32), count: u32, halves: [[[u8; 3]; 2]; 2]) -> Vec<u8> {
    let row = (width * 3).next_multiple_of(4);
    let size = row * height;
    let main = words(&[
        100_000,
        size * 10,
        0,
        0x10,
        count,
        0,
        1,
        size,
        width,
        height,
        0,
        0,
        0,
        0,
    ]);
    let mut stream = b"vidsDIB ".to_vec();
    stream.extend(words(&[0, 0, 0, 1, 10, 0, count, size, u32::MAX, 0, 0]));
    stream.extend(
        [width as u16, height as u16]
            .iter()
            .flat_map(|v| v.to_le_bytes()),
    );
    let format = words(&[40, width, height, 0x0018_0001, 0, size, 0, 0, 0, 0]);
    let (mut pictures, mut index, mut at) = (Vec::new(), Vec::new(), 4);
    for n in 0..count {
        let [above, below] = halves[usize::from(n >= count / 2)].map(|color| {
            let mut line = color.repeat(width as usize);
            line.resize(row as usize, 0);
            line.repeat(height as usize / 2)
        });
        // The lowest row comes first.
        pictures.push(chunk(b"00db", &[below, above].concat()));
        index.extend(b"00db");
        index.extend(words(&[0x10, at, size]));
        at += size + 8;
    }
    let head = list(
        b"LIST",
        b"hdrl",
        &[
            chunk(b"avih", &main),
            list(
                b"LIST",
                b"strl",
                &[chunk(b"strh", &stream), chunk(b"strf", &format)],
            ),
        ],
    );
    list(
        b"RIFF",
        b"AVI ",
        &[
            head,
            list(b"LIST", b"movi", &pictures),
            chunk(b"idx1", &index),
        ],
    )
}

/// The same silence in a Matroska file that never says how long it is, as a
/// recording that was cut off. A `picture` is there in a format that nobody
/// knows.
pub fn endless_mkv(picture: bool) -> Vec<u8> {
    fn part(id: &[u8], data: &[u8]) -> Vec<u8> {
        let size = (data.len() as u32 | 0x1000_0000).to_be_bytes();
        [id, &size, data].concat()
    }
    let head = [
        part(&[0x42, 0x82], b"matroska"),
        part(&[0x42, 0x87], &[4]),
        part(&[0x42, 0x85], &[2]),
    ];
    let sound = [part(&[0xb5], &44100f32.to_be_bytes()), part(&[0x9f], &[2])];
    let mut tracks = part(&[0xae], &{
        let size = [part(&[0xb0], &[64]), part(&[0xba], &[48])];
        [
            part(&[0xd7], &[2]),
            part(&[0x73, 0xc5], &[2]),
            part(&[0x83], &[1]),
            part(&[0x86], b"V_NOBODY"),
            part(&[0xe0], &size.concat()),
        ]
        .concat()
    });
    if !picture {
        tracks.clear();
    }
    let track = [
        part(&[0xd7], &[1]),
        part(&[0x73, 0xc5], &[1]),
        part(&[0x83], &[2]),
        part(&[0x86], b"A_MPEG/L3"),
        part(&[0xe1], &sound.concat()),
    ];
    let mut segment = [
        part(
            &[0x15, 0x49, 0xa9, 0x66],
            &part(&[0x2a, 0xd7, 0xb1], &[0x0f, 0x42, 0x40]),
        ),
        part(
            &[0x16, 0x54, 0xae, 0x6b],
            &[tracks, part(&[0xae], &track.concat())].concat(),
        ),
    ]
    .concat();
    for n in 0..200u32 {
        let mut frame = vec![0; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
        let block = [vec![0x81, 0, 0, 0x80], frame].concat();
        let time = (n * 1152 * 1000 / 44100).to_be_bytes();
        let cluster = [part(&[0xe7], &time), part(&[0xa3], &block)].concat();
        segment.extend(part(&[0x1f, 0x43, 0xb6, 0x75], &cluster));
    }
    // A size of only ones is an unknown one.
    let open = [
        0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    ];
    let head = part(&[0x1a, 0x45, 0xdf, 0xa3], &head.concat());
    [head, open.to_vec(), segment].concat()
}

/// A video in a format that nobody knows.
pub fn strange_avi() -> Vec<u8> {
    let mut data = avi(64, 48, 10);
    let format = data.windows(4).position(|w| w == b"strf").unwrap() + 8;
    data[format + 16..format + 20].copy_from_slice(b"NONE");
    data
}
