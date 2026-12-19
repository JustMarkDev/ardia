pub mod counted {
    pub use crate::counted_shared::*;
}

pub fn engine_clock_ms() -> i64 {
    crate::ids::now_ms()
}
