use super::ExtensionBridge;

#[kani::proof]
#[kani::unwind(14)]
fn only_exact_status_words_survive_scrubbing() {
    let bytes: [u8; 64] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let input = &bytes[..len];
    match ExtensionBridge::scrub(input) {
        ExtensionBridge::Disabled => {
            assert!(input == b"disabled");
        }
        ExtensionBridge::Ready => {
            assert!(input == b"ready");
        }
        ExtensionBridge::Disconnected => {
            assert!(input == b"disconnected");
        }
        ExtensionBridge::TimedOut => {
            assert!(input == b"timedOut");
        }
        ExtensionBridge::Unknown => {}
    }
}
