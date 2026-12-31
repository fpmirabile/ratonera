//! The layout of a report, and nothing about what it means.
//! `[report id, device, feature index, function << 4 | software id, parameters...]`.
//! Source: Solaar `base.py:90-98, 601-633, 729-767`.
pub const SHORT: u8 = 0x10;
pub const LONG: u8 = 0x11;
pub const SHORT_LEN: usize = 7;
pub const LONG_LEN: usize = 20;

/// Marks our requests, so that we recognise our answers. The mouse repeats it in each, also in
/// errors. Those that no known program uses (agents/logitech.md); 0 is the mouse itself.
///
/// This one is for pings, which are told apart by what they carry.
pub const PING_ID: u8 = 0x0C;
/// These are for everything else. See `link::Asked`.
pub const QUESTION_IDS: [u8; 4] = [0x04, 0x06, 0x09, 0x0E];

/// Answers in a short report are filled up with zeros.
pub type Params = [u8; 16];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// To us or to another program.
    Reply {
        index: u8,
        function: u8,
        software: u8,
        params: Params,
    },
    Event {
        index: u8,
        function: u8,
        params: Params,
    },
    /// An error from the mouse. `call` is the function byte of the request.
    Error { index: u8, call: u8, code: u8 },
    /// An error from the receiver, or from a mouse too old for HID++ 2.0.
    OldError { index: u8, call: u8, code: u8 },
    /// The receiver says that the radio link to the mouse came up or went down.
    Link { up: bool },
    /// The mouse no longer belongs to this receiver.
    Unpaired,
}

/// From 0x80 up, the byte is a command of HID++ 1.0 instead, and some of those write registers.
pub fn is_index(index: u8) -> bool {
    index < 0x80
}

/// `None` for anything that is not a well-formed message of `device`.
pub fn parse(report: &[u8], device: u8) -> Option<Incoming> {
    let long = match (report.first()?, report.len()) {
        (&SHORT, SHORT_LEN) => false,
        (&LONG, LONG_LEN) => true,
        _ => return None,
    };
    if report[1] != device {
        return None;
    }
    let (index, call) = (report[2], report[3]);
    let mut params = [0; 16];
    params[..report.len() - 4].copy_from_slice(&report[4..]);
    Some(match index {
        0xFF => Incoming::Error {
            index: call,
            call: params[0],
            code: params[1],
        },
        0x8F => Incoming::OldError {
            index: call,
            call: params[0],
            code: params[1],
        },
        // Flag 0x40 means "link lost". Source: Solaar `notifications.py:189-220`.
        0x41 if !long => Incoming::Link {
            up: params[0] & 0x40 == 0,
        },
        0x40 if !long => Incoming::Unpaired,
        0x40..=0x7F if !long => return None,
        _ if !is_index(index) => return None,
        _ if call & 0x0F == 0 => Incoming::Event {
            index,
            function: call >> 4,
            params,
        },
        _ => Incoming::Reply {
            index,
            function: call >> 4,
            software: call & 0x0F,
            params,
        },
    })
}

/// The mouse is always asked with long reports, as the kernel does (`hid-logitech-hidpp.c`).
pub fn request(device: u8, index: u8, call: u8, params: &Params) -> [u8; LONG_LEN] {
    let mut report = [0; LONG_LEN];
    report[..4].copy_from_slice(&[LONG, device, index, call]);
    report[4..].copy_from_slice(params);
    report
}

pub fn call_byte(function: u8, software: u8) -> u8 {
    function << 4 | software
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn known_messages() {
        // [10, slot, 41, protocol, flags, wpid low, high]
        let link = |flags| parse(&[0x10, 1, 0x41, 0x04, flags, 0x99, 0x40], 1);
        assert_eq!(link(0x22), Some(Incoming::Link { up: true }));
        assert_eq!(link(0x62), Some(Incoming::Link { up: false }));

        let refused = parse(&[0x10, 1, 0x8F, 0x00, 0x1C, 0x09, 0], 1);
        let expected = Incoming::OldError {
            index: 0,
            call: 0x1C,
            code: 9,
        };
        assert_eq!(refused, Some(expected));
    }

    proptest! {
        #[test]
        fn any_bytes_are_survived(bytes in proptest::collection::vec(any::<u8>(), 0..40)) {
            let _ = parse(&bytes, 1);
        }

        #[test]
        fn only_whole_reports_of_our_mouse(mut bytes in proptest::collection::vec(any::<u8>(), 20)) {
            bytes[0] = LONG;
            bytes[1] = 2;
            prop_assert_eq!(parse(&bytes, 1), None);
            prop_assert_eq!(parse(&bytes[..19], 2), None);
        }
    }
}
