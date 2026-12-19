pub const ENTITLEMENT: &str = "com.apple.developer.web-browser.public-key-credential";

pub use crate::platform::passkeys::{access as authorization, entitled, request};
