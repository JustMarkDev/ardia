macro_rules! glyph {
    ($body:literal) => {
        concat!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"#000\" stroke-width=\"1.4\" stroke-linecap=\"round\" stroke-linejoin=\"round\">",
            $body,
            "</svg>"
        )
    };
}

macro_rules! icons {
    ($($name:ident => $key:literal, $body:literal;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($name,)+
        }

        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$name,)+];

            pub const fn key(self) -> &'static str {
                match self {
                    $(Icon::$name => concat!("ardia-icon:", $key),)+
                }
            }

            pub const fn svg(self) -> &'static str {
                match self {
                    $(Icon::$name => glyph!($body),)+
                }
            }
        }
    };
}

pub(super) use {glyph, icons};
