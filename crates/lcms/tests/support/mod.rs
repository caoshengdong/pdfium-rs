//! What the tests put through a transform. The program that recorded the
//! results of the C library has the same.

/// A 64-bit FNV-1a checksum.
pub fn checksum(state: u64, data: &[u8]) -> u64 {
    data.iter().fold(state, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    })
}

/// The state of [`checksum`] without any data.
pub const CHECKSUM_START: u64 = 0xcbf2_9ce4_8422_2325;

/// Numbers that look random (xorshift64*).
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as usize
    }

    fn below(&mut self, n: usize) -> usize {
        self.next() % n
    }
}

/// Colours of one, three or four bytes: all grays, a grid, and random ones.
pub fn colours(channels: usize) -> Vec<u8> {
    let mut colours: Vec<u8> = (0..=255).flat_map(|v| vec![v; channels]).collect();
    if channels > 1 {
        let nodes: usize = if channels == 3 { 16 } else { 6 };
        for index in 0..nodes.pow(channels as u32) {
            for channel in 0..channels {
                let node = index / nodes.pow(channel as u32) % nodes;
                colours.push((node * 255 / (nodes - 1)) as u8);
            }
        }
        let mut random = Random(1);
        colours.extend((0..3000 * channels).map(|_| random.next() as u8));
    }
    colours
}

/// Lab colours in floating point, some of them outside of the usual range.
pub fn lab_colours() -> Vec<[f32; 3]> {
    let bytes = colours(3);
    let lab = |c: &[u8]| {
        [
            f32::from(c[0]) * 0.41,
            f32::from(c[1]) - 128.0,
            f32::from(c[2]) * 1.1 - 140.0,
        ]
    };
    bytes.as_chunks::<3>().0.iter().map(|c| lab(c)).collect()
}

/// The profile with some damage, which depends on `seed`.
pub fn damaged(profile: &[u8], seed: u64) -> Vec<u8> {
    let mut random = Random(seed * 2 + 1);
    let mut data = profile.to_vec();
    let entries = usize::from(data[131]);
    let mut set = |at: usize, value: u8| {
        if let Some(byte) = data.get_mut(at) {
            *byte = value;
        }
    };
    match random.below(8) {
        0 => {
            data.truncate(random.below(profile.len()));
        }
        1 => {
            // The header
            let at = [0, 2, 3, 8, 9, 12, 15, 16, 18, 20, 23, 36, 67][random.below(13)];
            set(at, random.next() as u8);
        }
        2 => {
            // The directory of tags
            set(128 + random.below(4 + entries * 12), random.next() as u8);
        }
        3 => {
            let spaces = [b"RGB ", b"GRAY", b"CMYK", b"Lab ", b"XYZ ", b"HSV "];
            let space = spaces[random.below(6)];
            let at = 16 + 4 * random.below(2);
            for (i, byte) in space.iter().enumerate() {
                set(at + i, *byte);
            }
        }
        _ => {
            // The start of a tag, where its counts and offsets are
            for _ in 0..1 + random.below(3) {
                let entry = 132 + 12 * random.below(entries.max(1));
                let start = profile.get(entry + 6..entry + 8);
                let start = start.map_or(0, |b| usize::from(b[0]) * 256 + usize::from(b[1]));
                let value = [0, 1, 2, 3, 0x7f, 0x80, 0xff, random.next()][random.below(8)];
                set(start + random.below(64), value as u8);
            }
        }
    }
    data
}
