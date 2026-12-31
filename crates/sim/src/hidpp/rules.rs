//! What may never be sent to a mouse, written down a second time and independently of the list in
//! `ratonera_proto`: a mistake there must not hide itself here.
//!
//! Everything not known to be harmless counts as a violation.

/// `left` is the slot of the real left button, whatever any device file says.
pub fn violation(feature: u16, function: u8, p: &[u8; 16], count: u8, left: u8) -> Option<String> {
    let why = match (feature, function) {
        (0x00C0..=0x00D0, _) => "firmware update",
        (0x1802, _) => "reset",
        (0x1500, _) => "pairing",
        (0x1800..=0x18FF, _) => "factory function",
        (0x1E00, _) => "hidden features",
        (0x0020, 1..) => "configuration cookie",
        (0x2121, _) => "the wheel belongs to the kernel",
        (0x8071, 1) if p[12] != 1 => "stores a light effect for good",
        (0x8070, 3) if p[12] != 0 => "stores a light effect for good",
        (0x8081, 7) if p[0] != 0 => "stores the colours for good",
        (0x8071, 7) if p[0] != 0 => "changes when the mouse rests, perhaps for good",
        (0x8071, 5) if !matches!(p[..3], [0, 0, 0] | [1, 0, 0] | [1, 3, 2 | 4]) => "unknown claim",
        (0x8071, 8) if p[0] > 1 || p[1] != p[0] || p[2..] != [0; 14] => {
            "another power of the lights than full"
        }
        (0x8070, 8) if !matches!(p[..2], [0, 0] | [1, 1]) => "unknown claim",
        (0x8100, 6..=8) => "writes the stored profiles",
        (0x8100, 1) if !matches!(p[0], 1 | 2) => "unknown mode",
        (0x8110, 4) if p[usize::from(left)] != 1 => "takes away the left click",
        (0x8110, 4) if p[usize::from(count)..].iter().any(|b| *b != 0) => "longer than the mouse",
        (0x0000, 0..=1)
        | (0x0001, 0..=1)
        | (0x0003, 0..=1)
        | (0x0005, 0..=2)
        | (0x1000, 0)
        | (0x1001, 0)
        | (0x1004, 0..=1)
        | (0x2201, 0..=3)
        | (0x2202, 1 | 2 | 5 | 6)
        | (0x8060, 0..=2)
        | (0x8061, 1..=3)
        | (0x8070, 0..=3 | 8)
        | (0x8071, 0 | 1 | 5 | 7 | 8)
        | (0x8081, 0 | 1 | 7)
        | (0x8100, 0..=2 | 4 | 5 | 11)
        | (0x8110, 0..=4) => return None,
        _ => "not known to be harmless",
    };
    Some(format!("feature {feature:#06x} function {function}: {why}"))
}

/// Requests that change something in the mouse.
pub fn is_write(feature: u16, function: u8, p: &[u8; 16]) -> bool {
    match (feature, function) {
        (0x8071, 5 | 7 | 8) => p[0] != 0,
        (0x2201, 3) | (0x2202, 6) | (0x8060, 2) | (0x8061, 3) | (0x8100, 1) => true,
        (0x8110, 1 | 2 | 4) | (0x8070, 3 | 8) | (0x8071, 1) | (0x8081, 1..) => true,
        _ => false,
    }
}
