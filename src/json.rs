//! Writes JSON straight into the output. Building a tree of values first took
//! longer than finding the answer.

#[derive(Default)]
pub struct Json(pub Vec<u8>);

const HEX: &[u8; 16] = b"0123456789abcdef";

impl Json {
    pub fn raw(&mut self, text: &str) -> &mut Self {
        self.0.extend_from_slice(text.as_bytes());
        self
    }

    pub fn null(&mut self) {
        self.raw("null");
    }

    pub fn number(&mut self, mut value: u32) -> &mut Self {
        let mut digits = [0u8; 10];
        let mut at = digits.len();
        loop {
            at -= 1;
            digits[at] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        self.0.extend_from_slice(&digits[at..]);
        self
    }

    fn escaped(&mut self, text: &str) {
        let bytes = text.as_bytes();
        let mut done = 0;
        for (at, &byte) in bytes.iter().enumerate() {
            if byte >= 0x20 && byte != b'"' && byte != b'\\' {
                continue;
            }
            self.0.extend_from_slice(&bytes[done..at]);
            match byte {
                b'"' | b'\\' => self.0.extend_from_slice(&[b'\\', byte]),
                b'\n' => self.0.extend_from_slice(b"\\n"),
                _ => self.0.extend_from_slice(&[
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[usize::from(byte >> 4)],
                    HEX[usize::from(byte & 15)],
                ]),
            }
            done = at + 1;
        }
        self.0.extend_from_slice(&bytes[done..]);
    }

    pub fn text(&mut self, text: &str) -> &mut Self {
        self.texts(&[text])
    }

    /// One string made of several parts.
    pub fn texts(&mut self, parts: &[&str]) -> &mut Self {
        self.0.push(b'"');
        for part in parts {
            self.escaped(part);
        }
        self.0.push(b'"');
        self
    }

    pub fn list<T>(&mut self, items: impl IntoIterator<Item = T>, mut each: impl FnMut(&mut Self, T)) -> &mut Self {
        self.0.push(b'[');
        for (index, item) in items.into_iter().enumerate() {
            if index > 0 {
                self.0.push(b',');
            }
            each(self, item);
        }
        self.0.push(b']');
        self
    }
}
