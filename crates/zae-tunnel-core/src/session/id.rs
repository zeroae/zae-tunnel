use std::fmt;

/// A random UUID.
#[derive(Clone, Copy)]
pub(crate) struct Id(pub(crate) [u8; 16]);

impl Id {
    pub(crate) fn new(random: &mut impl FnMut(&mut [u8])) -> Id {
        let mut bytes = [0; 16];
        random(&mut bytes);
        // Version 4, and the variant of RFC 9562.
        bytes[6] = bytes[6] & 0x0f | 0x40;
        bytes[8] = bytes[8] & 0x3f | 0x80;
        Id(bytes)
    }
}

impl fmt::Display for Id {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, byte) in self.0.iter().enumerate() {
            if matches!(at, 4 | 6 | 8 | 10) {
                write!(formatter, "-")?;
            }
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}
