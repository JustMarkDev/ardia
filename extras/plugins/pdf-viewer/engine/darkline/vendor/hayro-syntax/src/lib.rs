/*!
A low-level library for reading PDF files.

This crate implements the `Syntax` chapter of the PDF reference, and therefore
serves as a very good basis for building various abstractions on top of it, without having to reimplement
the PDF parsing logic.

This crate does not provide more high-level functionality, such as parsing fonts or color spaces.
Such functionality is out-of-scope for `hayro-syntax`, since this crate is supposed to be
as *light-weight* and *application-agnostic* as possible.

Functionality-wise, this crate is therefore close to feature-complete. The main missing feature
is support for password-protected documents. In addition to that, more low-level APIs might be
added in the future.

The crate is `no_std` compatible but requires an allocator to be available.

# Example
This short example shows you how to load a PDF file and iterate over the content streams of all
pages (it reads a file from hayro's repository, which isn't vendored: compiled, not run).
```rust,no_run
use hayro_syntax::Pdf;
use std::path::PathBuf;

// First load the data that constitutes the PDF file.
let data = std::fs::read(
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/pdfs/custom/text_with_rise.pdf"),
)
.unwrap();

// Then create a new PDF file from it.
//
// Here we are just unwrapping in case reading the file failed, but you
// might instead want to apply proper error handling.
let pdf = Pdf::new(data).unwrap();

// First access all pages, and then iterate over the operators of each page's
// content stream and print them.
let pages = pdf.pages();
for page in pages.iter() {
    let mut ops = page.typed_operations();

    while let Some(op) = ops.next() {
        println!("{op}");
    }
}
```

# Safety
When the `unsafe` feature is disabled, there is only use of `unsafe` in `hayro-syntax`.
We also unconditionally use the `smallvec` crate which uses unsafe internally, but that's
it.

For better performance, it is strongly recommended to enable the `unsafe` feature,
which does result in slightly more unsafe code being, but does give better performance:
- We will use the `flate2` crate for decoding flate streams.
- SIMD will be enabled to accelerate decoding of images.
- `memchr` will be used to accelerate some of the fallback parsing code.

# Features
The supported features include:
- Parsing xref tables in all its possible formats, including xref streams.
- Best-effort attempt at repairing PDF files with broken xref tables.
- Parsing of all objects types (also in object streams).
- Parsing and decoding PDF streams.
- Iterating over pages as well as their content streams in a typed or untyped fashion.
- The crate is very lightweight, especially in comparison to other PDF crates.

# Limitations
- There are still a few features missing, for example, support for
  password-protected PDFs. In addition to that, many properties (like page annotations) are
  currently not exposed.
- This crate is for read-only processing, you cannot directly use it to manipulate PDF files.
  If you need to do that, there are other crates in the Rust ecosystem that are suitable for this.
*/

#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]

extern crate alloc;

pub(crate) mod math;
pub(crate) mod sync;

mod data;
pub(crate) mod filter;
pub(crate) mod pdf;
pub(crate) mod trivia;
pub(crate) mod util;

pub mod content;
mod crypto;
#[cfg(test)]
mod repair_tests;
pub mod metadata;
pub mod object;
pub mod page;
pub mod transform;
pub mod xref;

// We only expose them so hayro-interpret can use them, but they are not intended
// to be used by others
#[doc(hidden)]
pub mod bit_reader;
#[doc(hidden)]
pub mod byte_reader;
#[doc(hidden)]
pub mod reader;

pub use data::PdfData;

/// Patched (ours): the most bytes one stream may decode to. Decoders stop there, or refuse an image
/// that would be larger, so a small compressed "bomb" can't allocate gigabytes. Real images
/// reach 808 MiB decoded (a 12608 x 16806 JPEG 2000 at four bytes a pixel; fax and JBIG2 scans
/// at a byte a pixel 530-560 MiB), hence 1 GiB.
static MAX_DECODED_LEN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(1 << 30);

/// Set the most bytes one stream may decode to (default 1 GiB). A stream that decodes to
/// more is cut off there, an image that would is refused.
pub fn set_max_decoded_len(bytes: usize) {
    MAX_DECODED_LEN.store(bytes.max(1), core::sync::atomic::Ordering::Relaxed);
}

#[cfg(feature = "std")]
std::thread_local! {
    /// Patched (ours): this thread's limit within the global one ([`with_max_decoded_len`]).
    static THREAD_MAX_DECODED_LEN: core::cell::Cell<usize> = const { core::cell::Cell::new(usize::MAX) };
}

/// The current limit (see [`set_max_decoded_len`], and [`with_max_decoded_len`] for this thread).
pub fn max_decoded_len() -> usize {
    let limit = MAX_DECODED_LEN.load(core::sync::atomic::Ordering::Relaxed);
    #[cfg(feature = "std")]
    let limit = limit.min(THREAD_MAX_DECODED_LEN.with(|l| l.get()));
    limit
}

/// Patched (ours): runs `f` with this thread's decodes limited to `bytes` as well (never past
/// the limit already in force), as a renderer giving one image what's left of its budget does:
/// an image past it decodes smaller, as one past the global limit does, or is refused. The
/// limit before is restored after, `f` unwinding too.
#[cfg(feature = "std")]
pub fn with_max_decoded_len<R>(bytes: usize, f: impl FnOnce() -> R) -> R {
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            THREAD_MAX_DECODED_LEN.with(|l| l.set(self.0));
        }
    }
    let _restore = Restore(THREAD_MAX_DECODED_LEN.with(|l| l.replace(bytes.max(1).min(l.get()))));
    f()
}
pub use filter::*;
pub use pdf::*;
