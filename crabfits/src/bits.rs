/// Reads bits, the highest of each byte first, eight bytes at a time.
///
/// Past the end it gives zeros; whoever uses it asks `overrun` when done, not at every step.
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    next: usize,
    /// Bits already taken from `data`, against the left side.
    word: u64,
    /// How many of them are certain.
    have: u32,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, next: 0, word: 0, have: 0 }
    }

    /// Leaves at least 56 bits ready.
    #[inline(always)]
    pub fn fill(&mut self) {
        if let Some(b) = self.data.get(self.next..).and_then(|d| d.first_chunk::<8>()) {
            self.word |= u64::from_be_bytes(*b) >> self.have;
            let taken = (63 - self.have) >> 3;
            self.next += taken as usize;
            self.have += taken * 8;
        } else {
            self.fill_at_the_end();
        }
    }

    #[cold]
    fn fill_at_the_end(&mut self) {
        // Match fill's 56..=63 invariant, even when the last word is byte aligned.
        while self.have < 56 {
            let b = self.data.get(self.next).copied().unwrap_or(0);
            self.word |= u64::from(b) << (56 - self.have);
            self.next += 1;
            self.have += 8;
        }
    }

    #[inline(always)]
    pub fn have(&self) -> u32 {
        self.have
    }

    /// The bits ready, against the left side.
    #[inline(always)]
    pub fn peek(&self) -> u64 {
        self.word
    }

    /// Drops bits that are ready; fewer than 64.
    #[inline(always)]
    pub fn drop(&mut self, n: u32) {
        self.word <<= n;
        self.have -= n;
    }

    /// Between 1 and 56 bits.
    #[inline(always)]
    pub fn take(&mut self, n: u32) -> u64 {
        if self.have < n {
            self.fill();
        }
        let v = self.word >> (64 - n);
        self.drop(n);
        v
    }

    /// Whether more bits were read than there were.
    pub fn overrun(&self) -> bool {
        self.next * 8 - self.have as usize > self.data.len() * 8
    }

    /// First byte not touched yet.
    pub fn whole_bytes(&self) -> usize {
        (self.next * 8 - self.have as usize).div_ceil(8)
    }
}
