macro_rules! macos_main {
    ($($body:tt)*) => {
        fn main() {
            #[cfg(target_os = "macos")]
            {
                $($body)*
            }
        }
    };
}

pub(crate) use macos_main;
