use super::RgbaColor;

pub use super::system::{MASTERCARD_ORANGE, MASTERCARD_RED};

pub const VISA: RgbaColor = RgbaColor::hex(0x1A1F71);
pub const MASTERCARD: RgbaColor = RgbaColor::hex(0x1C1C1E);
pub const AMEX: RgbaColor = RgbaColor::hex(0x2E77BC);
pub const DISCOVER: RgbaColor = RgbaColor::hex(0xFF6000);
pub const DINERS: RgbaColor = RgbaColor::hex(0x0079BE);
pub const JCB: RgbaColor = RgbaColor::hex(0x0B7A3E);
pub const UNIONPAY: RgbaColor = RgbaColor::hex(0xD7282F);
pub const GENERIC: RgbaColor = RgbaColor::hex(0x8E8E93);
pub const INK: RgbaColor = RgbaColor::WHITE;

pub fn fill(network: &str) -> RgbaColor {
    match network {
        "visa" => VISA,
        "mastercard" => MASTERCARD,
        "amex" => AMEX,
        "discover" => DISCOVER,
        "diners" => DINERS,
        "jcb" => JCB,
        "unionpay" => UNIONPAY,
        _ => GENERIC,
    }
}
