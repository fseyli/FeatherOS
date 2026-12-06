//! Headless/remote installer pairing, session tokens, lockout, and QR rendering.
//!
//! Security invariants:
//! - Never expose unauthenticated disk or installation APIs on the LAN.
//! - Pairing code rotates every 10 minutes (6 digits + 4-word phrase).
//! - 5 consecutive failed codes lock that IP out for 10 minutes.
//! - Paired sessions use 256-bit random HttpOnly SameSite=Strict cookies with expiry.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

use rand_core::{OsRng, RngCore};
use serde::Serialize;
use subtle::ConstantTimeEq;

pub const PAIRING_COOKIE: &str = "feather_installer_session";
const CODE_ROTATION: Duration = Duration::from_secs(10 * 60);
const SESSION_TTL: Duration = Duration::from_secs(2 * 60 * 60);
const MAX_ATTEMPTS: u32 = 5;
const LOCKOUT_DURATION: Duration = Duration::from_secs(10 * 60);

const WORDS: [&str; 64] = [
    "amber", "anchor", "apple", "aspen", "birch", "brook", "cedar", "cloud",
    "clover", "coral", "creek", "delta", "ember", "falcon", "feather", "fern",
    "flint", "forest", "frost", "garden", "glacier", "granite", "harbor", "hazel",
    "hollow", "island", "ivory", "jasper", "juniper", "lantern", "laurel", "linden",
    "maple", "meadow", "mist", "moss", "north", "oak", "olive", "orchid",
    "pebble", "pine", "plume", "quartz", "rain", "ridge", "river", "robin",
    "rowan", "sage", "seven", "shell", "silver", "slate", "spruce", "stone",
    "summit", "swift", "thistle", "timber", "valley", "willow", "wind", "wren",
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingInfo {
    pub code: String,
    pub code_formatted: String,
    pub phrase: String,
    pub rotates_in_secs: u64,
    pub paired_devices: usize,
}

struct ActiveCode {
    digits: String,
    phrase: String,
    created_at: Instant,
}

struct LockEntry {
    failures: u32,
    locked_until: Option<Instant>,
}

pub struct PairingManager {
    inner: Mutex<PairingInner>,
}

struct PairingInner {
    active: ActiveCode,
    sessions: HashMap<String, Instant>,
    attempts: HashMap<IpAddr, LockEntry>,
}

impl Default for PairingManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PairingManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(PairingInner {
                active: generate_code(),
                sessions: HashMap::new(),
                attempts: HashMap::new(),
            }),
        }
    }

    pub fn info(&self) -> PairingInfo {
        let mut guard = self.inner.lock().unwrap();
        maybe_rotate(&mut guard);
        prune_sessions(&mut guard);
        let elapsed = guard.active.created_at.elapsed();
        let remaining = CODE_ROTATION.saturating_sub(elapsed).as_secs();
        let digits = guard.active.digits.clone();
        let formatted = format!("{} {}", &digits[..3], &digits[3..]);
        PairingInfo {
            code: digits,
            code_formatted: formatted,
            phrase: guard.active.phrase.clone(),
            rotates_in_secs: remaining,
            paired_devices: guard.sessions.len(),
        }
    }

    /// Verify either the 6-digit code (spaces ignored) or the 4-word phrase.
    /// Returns a new session token on success or an error message + optional lockout seconds.
    pub fn verify(&self, ip: IpAddr, input: &str) -> Result<String, (String, Option<u64>)> {
        let mut guard = self.inner.lock().unwrap();
        maybe_rotate(&mut guard);
        let now = Instant::now();

        if let Some(entry) = guard.attempts.get(&ip)
            && let Some(until) = entry.locked_until
            && until > now
        {
            let secs = until.duration_since(now).as_secs().max(1);
            return Err((
                format!("Too many wrong codes. Try again in {} min {} s.", secs / 60, secs % 60),
                Some(secs),
            ));
        }

        let normalized_digits: String = input.chars().filter(|c| c.is_ascii_digit()).collect();
        let normalized_words = input
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|w| !w.is_empty())
            .map(|w| w.to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join(" · ");

        let digits_match = normalized_digits.len() == guard.active.digits.len()
            && bool::from(normalized_digits.as_bytes().ct_eq(guard.active.digits.as_bytes()));
        let phrase_match = !normalized_words.is_empty()
            && normalized_words.len() == guard.active.phrase.len()
            && bool::from(normalized_words.as_bytes().ct_eq(guard.active.phrase.as_bytes()));

        if digits_match || phrase_match {
            guard.attempts.remove(&ip);
            let mut bytes = [0u8; 32];
            OsRng.fill_bytes(&mut bytes);
            let token = hex::encode(bytes);
            guard.sessions.insert(token.clone(), now + SESSION_TTL);
            return Ok(token);
        }

        let entry = guard.attempts.entry(ip).or_insert(LockEntry { failures: 0, locked_until: None });
        entry.failures += 1;
        if entry.failures >= MAX_ATTEMPTS {
            entry.failures = 0;
            entry.locked_until = Some(now + LOCKOUT_DURATION);
            Err((
                "5 wrong codes entered — pairing locked for 10 minutes.".into(),
                Some(LOCKOUT_DURATION.as_secs()),
            ))
        } else {
            let left = MAX_ATTEMPTS - entry.failures;
            Err((format!("Invalid pairing code. {left} attempts left before lockout."), None))
        }
    }

    pub fn validate_session(&self, token: &str) -> bool {
        let mut guard = self.inner.lock().unwrap();
        let now = Instant::now();
        if let Some(exp) = guard.sessions.get_mut(token)
            && *exp > now
        {
            *exp = now + SESSION_TTL;
            return true;
        }
        guard.sessions.remove(token);
        false
    }

    /// Directly issue a session token (used for tests or local trusted bootstrap).
    #[cfg(test)]
    pub fn force_code_for_test(&self, digits: &str) {
        let mut guard = self.inner.lock().unwrap();
        guard.active.digits = digits.into();
    }
}

fn maybe_rotate(inner: &mut PairingInner) {
    if inner.active.created_at.elapsed() >= CODE_ROTATION {
        inner.active = generate_code();
    }
}

fn prune_sessions(inner: &mut PairingInner) {
    let now = Instant::now();
    inner.sessions.retain(|_, exp| *exp > now);
}

fn generate_code() -> ActiveCode {
    let mut buf = [0u8; 8];
    OsRng.fill_bytes(&mut buf);
    let n = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) % 1_000_000;
    let digits = format!("{n:06}");
    let phrase = (0..4)
        .map(|i| WORDS[(buf[4 + i] as usize) % WORDS.len()])
        .collect::<Vec<_>>()
        .join(" · ");
    ActiveCode { digits, phrase, created_at: Instant::now() }
}

// ---------------------------------------------------------------------------
// Compact pure-Rust QR code encoder (ISO/IEC 18004, Byte mode, ECC-L, V1..V6)
// ---------------------------------------------------------------------------

struct QrSpec {
    version: usize,
    size: usize,
    data_codewords: usize,
    ec_codewords: usize,
    alignment: &'static [usize],
}

const QR_SPECS: [QrSpec; 6] = [
    QrSpec { version: 1, size: 21, data_codewords: 19, ec_codewords: 7, alignment: &[] },
    QrSpec { version: 2, size: 25, data_codewords: 34, ec_codewords: 10, alignment: &[6, 18] },
    QrSpec { version: 3, size: 29, data_codewords: 55, ec_codewords: 15, alignment: &[6, 22] },
    QrSpec { version: 4, size: 33, data_codewords: 80, ec_codewords: 20, alignment: &[6, 26] },
    QrSpec { version: 5, size: 37, data_codewords: 108, ec_codewords: 26, alignment: &[6, 30] },
    QrSpec { version: 6, size: 41, data_codewords: 136, ec_codewords: 36, alignment: &[6, 34] },
];

pub struct QrMatrix {
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    pub fn get(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }

    pub fn to_svg(&self) -> String {
        let q = 2usize;
        let total = self.size + q * 2;
        let mut path = String::new();
        for y in 0..self.size {
            for x in 0..self.size {
                if self.get(x, y) {
                    path.push_str(&format!("M{} {}h1v1h-1z", x + q, y + q));
                }
            }
        }
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {total} {total}" shape-rendering="crispEdges"><rect width="{total}" height="{total}" fill="#FFFFFF"/><path fill="#16181D" d="{path}"/></svg>"##
        )
    }

    /// Render compact UTF-8 half-block QR for Linux TTY console display.
    pub fn to_ansi(&self) -> String {
        let mut out = String::new();
        let pad = 2usize;
        let total = self.size + pad * 2;
        let is_dark = |x: usize, y: usize| -> bool {
            if x < pad || y < pad || x >= pad + self.size || y >= pad + self.size {
                false
            } else {
                self.get(x - pad, y - pad)
            }
        };
        let mut y = 0;
        while y < total {
            for x in 0..total {
                let top = is_dark(x, y);
                let bot = if y + 1 < total { is_dark(x, y + 1) } else { false };
                // Inverted for dark terminal background (light modules = full blocks).
                let ch = match (top, bot) {
                    (false, false) => '█',
                    (false, true) => '▀',
                    (true, false) => '▄',
                    (true, true) => ' ',
                };
                out.push(ch);
            }
            out.push('\n');
            y += 2;
        }
        out
    }
}

/// Encode short URL/payload (up to 134 bytes) into a standard ECC-L QR matrix.
pub fn encode_qr(payload: &str) -> Option<QrMatrix> {
    let bytes = payload.as_bytes();
    let spec = QR_SPECS.iter().find(|s| bytes.len() + 2 <= s.data_codewords)?;

    // Build bit stream: Byte mode (0100), 8-bit length, payload, terminator, pad bytes.
    let mut bits = Vec::with_capacity(spec.data_codewords * 8);
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, bytes.len() as u32, 8);
    for &b in bytes {
        push_bits(&mut bits, b as u32, 8);
    }
    let capacity_bits = spec.data_codewords * 8;
    let term = (capacity_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, term);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut data = Vec::with_capacity(spec.data_codewords);
    for chunk in bits.chunks(8) {
        let mut byte = 0u8;
        for &b in chunk {
            byte = (byte << 1) | u8::from(b);
        }
        data.push(byte);
    }
    let pads = [0xECu8, 0x11u8];
    let mut pad_i = 0;
    while data.len() < spec.data_codewords {
        data.push(pads[pad_i % 2]);
        pad_i += 1;
    }

    // Version 6 ECC-L uses 2 blocks of (68 data, 18 ec); V1..V5 use 1 block.
    let codewords = if spec.version == 6 {
        let b1 = &data[..68];
        let b2 = &data[68..];
        let ec1 = rs_compute(b1, 18);
        let ec2 = rs_compute(b2, 18);
        let mut all = Vec::with_capacity(172);
        for i in 0..68 {
            all.push(b1[i]);
            all.push(b2[i]);
        }
        for i in 0..18 {
            all.push(ec1[i]);
            all.push(ec2[i]);
        }
        all
    } else {
        let ec = rs_compute(&data, spec.ec_codewords);
        let mut all = data;
        all.extend_from_slice(&ec);
        all
    };

    let n = spec.size;
    let mut modules = vec![false; n * n];
    let mut reserved = vec![false; n * n];

    // Finder patterns + separators
    place_finder(&mut modules, &mut reserved, n, 0, 0);
    place_finder(&mut modules, &mut reserved, n, n - 7, 0);
    place_finder(&mut modules, &mut reserved, n, 0, n - 7);

    // Timing patterns
    for i in 8..n - 8 {
        let dark = i % 2 == 0;
        set_fn(&mut modules, &mut reserved, n, i, 6, dark);
        set_fn(&mut modules, &mut reserved, n, 6, i, dark);
    }

    // Alignment pattern (V2..V6 have single center at (align[1], align[1]))
    if spec.alignment.len() == 2 {
        let c = spec.alignment[1];
        for dy in -2i32..=2 {
            for dx in -2i32..=2 {
                let dark = dx.abs().max(dy.abs()) != 1;
                set_fn(&mut modules, &mut reserved, n, (c as i32 + dx) as usize, (c as i32 + dy) as usize, dark);
            }
        }
    }

    // Reserve format info areas + dark module
    for i in 0..9 {
        if i != 6 {
            reserved[8 * n + i] = true;
            reserved[i * n + 8] = true;
        }
    }
    for i in 0..8 {
        reserved[8 * n + (n - 1 - i)] = true;
        reserved[(n - 1 - i) * n + 8] = true;
    }
    set_fn(&mut modules, &mut reserved, n, 8, n - 8, true);

    // Place data bits in upward/downward zigzag
    let mut bit_idx = 0usize;
    let total_bits = codewords.len() * 8;
    let mut col = (n as i32) - 1;
    let mut upward = true;
    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        for step in 0..n {
            let y = if upward { n - 1 - step } else { step };
            for dx in 0..2 {
                let x = (col - dx) as usize;
                if !reserved[y * n + x] {
                    let bit = if bit_idx < total_bits {
                        ((codewords[bit_idx / 8] >> (7 - (bit_idx % 8))) & 1) != 0
                    } else {
                        false
                    };
                    // Mask 0: (x + y) % 2 == 0
                    let masked = bit ^ ((x + y) % 2 == 0);
                    modules[y * n + x] = masked;
                    bit_idx += 1;
                }
            }
        }
        upward = !upward;
        col -= 2;
    }

    // Format info for ECC-L (01) + Mask 0 (000) -> 15-bit BCH(15,5) XOR 0x5412 = 0x77C4
    let fmt: u16 = 0x77C4;
    let coords1 = [
        (0, 8), (1, 8), (2, 8), (3, 8), (4, 8), (5, 8), (7, 8), (8, 8),
        (8, 7), (8, 5), (8, 4), (8, 3), (8, 2), (8, 1), (8, 0),
    ];
    for (i, &(x, y)) in coords1.iter().enumerate() {
        modules[y * n + x] = ((fmt >> (14 - i)) & 1) != 0;
    }
    for i in 0..7 {
        modules[(n - 1 - i) * n + 8] = ((fmt >> (14 - i)) & 1) != 0;
    }
    for i in 0..8 {
        modules[8 * n + (n - 8 + i)] = ((fmt >> (7 - i)) & 1) != 0;
    }

    Some(QrMatrix { size: n, modules })
}

fn push_bits(out: &mut Vec<bool>, val: u32, count: usize) {
    for i in (0..count).rev() {
        out.push(((val >> i) & 1) != 0);
    }
}

fn set_fn(modules: &mut [bool], reserved: &mut [bool], n: usize, x: usize, y: usize, dark: bool) {
    modules[y * n + x] = dark;
    reserved[y * n + x] = true;
}

fn place_finder(modules: &mut [bool], reserved: &mut [bool], n: usize, ox: usize, oy: usize) {
    for dy in -1i32..=7 {
        for dx in -1i32..=7 {
            let x = ox as i32 + dx;
            let y = oy as i32 + dy;
            if x < 0 || y < 0 || x >= n as i32 || y >= n as i32 {
                continue;
            }
            let dark = (0..=6).contains(&dx)
                && (0..=6).contains(&dy)
                && (dx == 0 || dx == 6 || dy == 0 || dy == 6 || ((2..=4).contains(&dx) && (2..=4).contains(&dy)));
            set_fn(modules, reserved, n, x as usize, y as usize, dark);
        }
    }
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    p
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        let mut next = vec![0u8; poly.len() + 1];
        for (i, &c) in poly.iter().enumerate() {
            next[i] ^= c;
            next[i + 1] ^= gf_mul(c, root);
        }
        poly = next;
        root = gf_mul(root, 2);
    }
    poly
}

fn rs_compute(data: &[u8], ec_len: usize) -> Vec<u8> {
    let generator = rs_generator(ec_len);
    let mut rem = vec![0u8; ec_len];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.rotate_left(1);
        rem[ec_len - 1] = 0;
        for i in 0..ec_len {
            rem[i] ^= gf_mul(generator[i + 1], factor);
        }
    }
    rem
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn pairing_verifies_and_locks_out_after_five_failures() {
        let mgr = PairingManager::new();
        mgr.force_code_for_test("482916");
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50));

        for i in 0..4 {
            let err = mgr.verify(ip, "000000").unwrap_err();
            assert!(err.1.is_none(), "attempt {i} should not lock yet");
        }
        let locked = mgr.verify(ip, "000000").unwrap_err();
        assert_eq!(locked.1, Some(600));

        // Even the right code is refused while locked out.
        assert!(mgr.verify(ip, "482 916").is_err());

        // Another IP can still pair cleanly with formatted digits.
        let other_ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 51));
        let token = mgr.verify(other_ip, "482 916").unwrap();
        assert!(mgr.validate_session(&token));
        assert!(!mgr.validate_session("bogus"));
    }

    #[test]
    fn qr_encodes_setup_url() {
        let qr = encode_qr("http://feather-setup.local/?code=482916").unwrap();
        assert!(qr.size >= 29);
        // Top-left finder corners are dark
        assert!(qr.get(0, 0));
        assert!(qr.get(6, 0));
        assert!(qr.get(0, 6));
        assert!(qr.get(3, 3));
        assert!(qr.to_svg().starts_with("<svg "));
        assert!(!qr.to_ansi().is_empty());
    }
}
