//! Unpacks the pen's pictures, which are JBIG (ITU-T T.82): one layer, one black and white plane.

/// T.82 table 24: for each state the size of the less likely symbol's share, the next state after
/// a more likely and a less likely symbol, and whether the latter also swaps which one is likely.
const STATES: [(u32, u8, u8, bool); 113] = [
    (0x5a1d, 1, 1, true), (0x2586, 2, 14, false), (0x1114, 3, 16, false), (0x080b, 4, 18, false), (0x03d8, 5, 20, false),
    (0x01da, 6, 23, false), (0x00e5, 7, 25, false), (0x006f, 8, 28, false), (0x0036, 9, 30, false), (0x001a, 10, 33, false),
    (0x000d, 11, 35, false), (0x0006, 12, 9, false), (0x0003, 13, 10, false), (0x0001, 13, 12, false), (0x5a7f, 15, 15, true),
    (0x3f25, 16, 36, false), (0x2cf2, 17, 38, false), (0x207c, 18, 39, false), (0x17b9, 19, 40, false), (0x1182, 20, 42, false),
    (0x0cef, 21, 43, false), (0x09a1, 22, 45, false), (0x072f, 23, 46, false), (0x055c, 24, 48, false), (0x0406, 25, 49, false),
    (0x0303, 26, 51, false), (0x0240, 27, 52, false), (0x01b1, 28, 54, false), (0x0144, 29, 56, false), (0x00f5, 30, 57, false),
    (0x00b7, 31, 59, false), (0x008a, 32, 60, false), (0x0068, 33, 62, false), (0x004e, 34, 63, false), (0x003b, 35, 32, false),
    (0x002c, 9, 33, false), (0x5ae1, 37, 37, true), (0x484c, 38, 64, false), (0x3a0d, 39, 65, false), (0x2ef1, 40, 67, false),
    (0x261f, 41, 68, false), (0x1f33, 42, 69, false), (0x19a8, 43, 70, false), (0x1518, 44, 72, false), (0x1177, 45, 73, false),
    (0x0e74, 46, 74, false), (0x0bfb, 47, 75, false), (0x09f8, 48, 77, false), (0x0861, 49, 78, false), (0x0706, 50, 79, false),
    (0x05cd, 51, 48, false), (0x04de, 52, 50, false), (0x040f, 53, 50, false), (0x0363, 54, 51, false), (0x02d4, 55, 52, false),
    (0x025c, 56, 53, false), (0x01f8, 57, 54, false), (0x01a4, 58, 55, false), (0x0160, 59, 56, false), (0x0125, 60, 57, false),
    (0x00f6, 61, 58, false), (0x00cb, 62, 59, false), (0x00ab, 63, 61, false), (0x008f, 32, 61, false), (0x5b12, 65, 65, true),
    (0x4d04, 66, 80, false), (0x412c, 67, 81, false), (0x37d8, 68, 82, false), (0x2fe8, 69, 83, false), (0x293c, 70, 84, false),
    (0x2379, 71, 86, false), (0x1edf, 72, 87, false), (0x1aa9, 73, 87, false), (0x174e, 74, 72, false), (0x1424, 75, 72, false),
    (0x119c, 76, 74, false), (0x0f6b, 77, 74, false), (0x0d51, 78, 75, false), (0x0bb6, 79, 77, false), (0x0a40, 48, 77, false),
    (0x5832, 81, 80, true), (0x4d1c, 82, 88, false), (0x438e, 83, 89, false), (0x3bdd, 84, 90, false), (0x34ee, 85, 91, false),
    (0x2eae, 86, 92, false), (0x299a, 87, 93, false), (0x2516, 71, 86, false), (0x5570, 89, 88, true), (0x4ca9, 90, 95, false),
    (0x44d9, 91, 96, false), (0x3e22, 92, 97, false), (0x3824, 93, 99, false), (0x32b4, 94, 99, false), (0x2e17, 86, 93, false),
    (0x56a8, 96, 95, true), (0x4f46, 97, 101, false), (0x47e5, 98, 102, false), (0x41cf, 99, 103, false), (0x3c3d, 100, 104, false),
    (0x375e, 93, 99, false), (0x5231, 102, 105, false), (0x4c0f, 103, 106, false), (0x4639, 104, 107, false), (0x415e, 99, 103, false),
    (0x5627, 106, 105, true), (0x50e7, 107, 108, false), (0x4b85, 103, 109, false), (0x5597, 109, 110, false), (0x504f, 107, 111, false),
    (0x5a10, 111, 110, true), (0x5522, 109, 112, false), (0x59eb, 111, 112, true),
];

/// The context that says whether a row repeats the one above.
const SAME_AS_ABOVE: usize = 0x0E5;

#[derive(Debug)]
pub struct Unreadable;

/// What the decoder has learned about each context: its state, and the likely symbol.
struct Learned {
    state: [u8; 1024],
    likely: [u8; 1024],
}

/// The arithmetic decoder for one stripe.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    code: u32,
    waiting: u32,
    range: u32,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        let head = |i: usize| data.get(i).copied().unwrap_or(0) as u32;
        // 16 bits in use, 8 waiting
        Reader { data, at: 3, code: head(0) << 16 | head(1) << 8 | head(2), waiting: 8, range: 0x10000 }
    }

    #[inline]
    fn bit(&mut self, learned: &mut Learned, context: usize) -> u8 {
        let (share, after_likely, after_unlikely, swaps) = STATES[learned.state[context] as usize];
        let likely = learned.likely[context];
        self.range -= share;
        let lucky;
        if (self.code >> 8) < self.range {
            if self.range >= 0x8000 {
                return likely;
            }
            lucky = self.range >= share;
        } else {
            self.code -= self.range << 8;
            lucky = self.range < share;
            self.range = share;
        }
        let out;
        if lucky {
            learned.state[context] = after_likely;
            out = likely;
        } else {
            out = 1 - likely;
            if swaps {
                learned.likely[context] = out;
            }
            learned.state[context] = after_unlikely;
        }
        while self.range < 0x8000 {
            self.range <<= 1;
            self.code <<= 1;
            self.waiting -= 1;
            if self.waiting == 0 {
                self.code |= self.data.get(self.at).copied().unwrap_or(0) as u32;
                self.at += 1;
                self.waiting = 8;
            }
        }
        out
    }
}

fn number(data: &[u8], at: usize) -> Result<usize, Unreadable> {
    let four = data.get(at..at + 4).ok_or(Unreadable)?;
    Ok(u32::from_be_bytes([four[0], four[1], four[2], four[3]]) as usize)
}

/// The picture's rows, a byte for each dot: 1 is black.
pub fn unpack(data: &[u8]) -> Result<Vec<Vec<u8>>, Unreadable> {
    if data.len() < 20 || data[0] != 0 || data[1] != 0 || data[2] != 1 {
        return Err(Unreadable);
    }
    let (width, mut height, stripe) = (number(data, 4)?, number(data, 8)?, number(data, 12)?);
    let options = data[19];
    if width == 0 || width > 4096 || stripe == 0 || options & 0x40 != 0 {
        return Err(Unreadable);
    }
    let repeats = options & 0x08 != 0;
    let mut learned = Learned { state: [0; 1024], likely: [0; 1024] };
    // Two blank rows to begin with, and two dots of margin on both sides.
    let mut rows = vec![vec![0u8; width + 4]; 2];
    let (mut same, mut reach) = (false, 0usize);
    let mut at = 20;
    let mut moves: Vec<(usize, usize)> = Vec::new();
    while at < data.len() && rows.len() - 2 < height {
        // A stripe's data runs up to the next marker. FF 00 stands for a plain FF.
        let mut end = at;
        loop {
            match data[end.min(data.len())..].iter().position(|&b| b == 0xff) {
                Some(more) if end + more + 1 < data.len() => end += more,
                _ => {
                    end = data.len();
                    break;
                }
            }
            if data[end + 1] != 0 {
                break;
            }
            end += 2;
        }
        let kind = data.get(end + 1).copied().unwrap_or(2);
        if end == at && kind == 5 {
            height = height.min(number(data, at + 2)?); // the real height, known only once the scan is over
            at += 6;
            continue;
        }
        if end == at && kind == 6 {
            // the movable context dot moves
            let to = data.get(at + 6..at + 8).ok_or(Unreadable)?;
            if to[1] != 0 {
                return Err(Unreadable);
            }
            moves.push((number(data, at + 2)?, to[0] as usize));
            at += 8;
            continue;
        }
        if end == at && kind == 7 {
            at += 6 + number(data, at + 2)?; // a comment
            continue;
        }
        if kind != 2 && kind != 3 {
            break;
        }
        // The height can follow the last stripe.
        if data.get(end + 2..end + 4) == Some(&[0xff, 5]) {
            if let Ok(real) = number(data, end + 4) {
                height = height.min(real);
            }
        }
        let mut plain = Vec::with_capacity(end - at);
        let mut i = at;
        while i < end {
            plain.push(data[i]);
            i += if data[i] == 0xff && i + 1 < end && data[i + 1] == 0 { 2 } else { 1 };
        }
        let mut reader = Reader::new(&plain);
        for n in 0..stripe.min(height.saturating_sub(rows.len() - 2)) {
            for &(line, to) in &moves {
                if line == n {
                    reach = to;
                }
            }
            if repeats {
                same ^= reader.bit(&mut learned, SAME_AS_ABOVE) == 0;
                if same {
                    rows.push(rows[rows.len() - 1].clone());
                    continue;
                }
            }
            let new = row(&mut reader, &mut learned, width, &rows[rows.len() - 1], &rows[rows.len() - 2], reach);
            rows.push(new);
        }
        moves.clear();
        at = end + 2;
        if kind == 3 {
            return Err(Unreadable); // start afresh: pens don't
        }
    }
    Ok(rows[2..].iter().map(|r| r[2..width + 2].to_vec()).collect())
}

fn row(reader: &mut Reader, learned: &mut Learned, width: usize, above: &[u8], second: &[u8], reach: usize) -> Vec<u8> {
    let mut row = vec![0u8; width + 4];
    let mut a = (above[2] << 1 | above[3]) as usize; // the row above, up to one dot to the right
    let mut b = second[2] as usize; // the one above that, up to this dot
    let mut c = 0usize;
    for x in 2..width + 2 {
        a = (a << 1 | above[x + 2] as usize) & 31;
        b = (b << 1 | second[x + 1] as usize) & 7;
        let context = if reach > 0 {
            let moved = if x >= reach + 2 { row[x - reach] as usize } else { 0 };
            b << 7 | (a & 30) << 2 | moved << 2 | c
        } else {
            b << 7 | a << 2 | c
        };
        let dot = reader.bit(learned, context);
        row[x] = dot;
        c = (c << 1 | dot as usize) & 3;
    }
    row
}
