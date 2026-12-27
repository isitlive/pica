//! Shared 64-bit FNV-1a hashing helpers for cache keys, change signatures, and
//! stable on-disk local-history directory hashes.

/// FNV-1a 64-bit offset basis.
pub(crate) const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64-bit prime multiplier.
pub(crate) const FNV1A_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Streaming 64-bit FNV-1a hasher.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fnv1a64(u64);

impl Default for Fnv1a64 {
    fn default() -> Self {
        Self::new()
    }
}

impl Fnv1a64 {
    /// Creates a new hasher initialized to [`FNV1A_OFFSET_BASIS`].
    #[must_use]
    pub(crate) const fn new() -> Self {
        Self(FNV1A_OFFSET_BASIS)
    }

    /// Feeds raw bytes into the hash state.
    pub(crate) fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(FNV1A_PRIME);
        }
    }

    /// Mixes a 64-bit value directly into the hash state.
    pub(crate) fn update_u64(&mut self, value: u64) {
        self.0 ^= value;
        self.0 = self.0.wrapping_mul(FNV1A_PRIME);
    }

    /// Returns the current 64-bit hash digest.
    #[must_use]
    pub(crate) const fn finish(self) -> u64 {
        self.0
    }
}

/// Computes the 64-bit FNV-1a digest of `bytes`.
#[must_use]
pub(crate) fn fnv1a_u64(bytes: &[u8]) -> u64 {
    let mut hasher = Fnv1a64::new();
    hasher.update(bytes);
    hasher.finish()
}

/// Formats [`fnv1a_u64`] as a 16-character lowercase hex string.
#[must_use]
pub(crate) fn fnv1a_hex(bytes: &[u8]) -> String {
    format!("{:016x}", fnv1a_u64(bytes))
}
