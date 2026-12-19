//! Page timing: the transition played into a page (`/Trans`, ISO 32000-2 Table 164) and how
//! long the page stays up (`/Dur`). Both are page attributes, not inheritable ones, so each is
//! written on the page object itself: a page shown twice keeps its timing, and a later
//! `Op::SetPages` does not drop it.

use super::{EditDoc, real};
use crate::pdf::{Dict, Obj};
use crate::util::invalid;
use reader_core::{PageTransition, Result, TransitionDirection, TransitionStyle};

/// The longest `/Dur` a page may be given: a day. A viewer treating it as a timer cannot overflow.
const MAX_DURATION: f32 = 86_400.0;
/// The longest a moving style may run (ISO 32000's own ceiling for a sane presentation).
const MAX_TRANSITION: f32 = 60.0;

fn check_pages(d: &EditDoc, pages: &[usize], what: &str) -> Result<()> {
    if pages.is_empty() {
        return Err(invalid(format!("no pages to set a {what} on")));
    }
    for &p in pages {
        if p >= d.page_count() {
            return Err(invalid(format!("page {} isn't in the document ({} pages)", p + 1, d.page_count())));
        }
    }
    Ok(())
}

/// Set (`Some`) or remove (`None`) the transition into each page. `/Dm`, `/M`, `/Di`, `/SS` and
/// `/B` are written only where the style reads them, as a reader rejects a mismatched dictionary.
pub fn set_transitions(d: &mut EditDoc, pages: &[usize], transition: Option<&PageTransition>) -> Result<()> {
    check_pages(d, pages, "transition")?;
    if let Some(t) = transition {
        if !t.duration.is_finite() || t.duration <= 0.0 || t.duration > MAX_TRANSITION {
            return Err(invalid(format!("a transition's duration is more than 0 and at most {MAX_TRANSITION} seconds")));
        }
        if !t.scale.is_finite() || t.scale <= 0.0 {
            return Err(invalid("a transition's scale is a positive number"));
        }
    }
    for &p in pages {
        d.relax(p);
        let pr = d.page(p)?;
        let mut pd = d.get_dict(pr).ok_or_else(|| invalid("page object missing"))?;
        match transition {
            Some(t) => pd.set("Trans", Obj::Dict(transition_dict(t))),
            None => {
                pd.remove(b"Trans");
            }
        }
        d.set(pr, Obj::Dict(pd));
    }
    Ok(())
}

/// Set (`Some`) or remove (`None`) how long each page stays up before an automatic advance.
pub fn set_durations(d: &mut EditDoc, pages: &[usize], seconds: Option<f32>) -> Result<()> {
    check_pages(d, pages, "duration")?;
    if let Some(s) = seconds
        && (!s.is_finite() || s < 0.0 || s > MAX_DURATION)
    {
        return Err(invalid(format!("a page's duration is 0 to {MAX_DURATION} seconds")));
    }
    for &p in pages {
        d.relax(p);
        let pr = d.page(p)?;
        let mut pd = d.get_dict(pr).ok_or_else(|| invalid("page object missing"))?;
        match seconds {
            Some(s) => pd.set("Dur", real(s as f64)),
            None => {
                pd.remove(b"Dur");
            }
        }
        d.set(pr, Obj::Dict(pd));
    }
    Ok(())
}

/// The `/Trans` dictionary for `t`. `/D` is left out for `Replace`, whose duration is ignored.
fn transition_dict(t: &PageTransition) -> Dict {
    let t = t.normalized();
    let mut d = Dict::new();
    d.set("Type", Obj::name(b"Trans"));
    d.set("S", Obj::name(t.style.as_pdf_name().as_bytes()));
    if t.style != TransitionStyle::Replace {
        d.set("D", real(t.duration as f64));
    }
    if matches!(t.style, TransitionStyle::Split | TransitionStyle::Blinds) {
        d.set("Dm", Obj::name(t.dimension.as_pdf_name().as_bytes()));
    }
    if matches!(t.style, TransitionStyle::Split | TransitionStyle::Box | TransitionStyle::Fly) {
        d.set("M", Obj::name(t.motion.as_pdf_name().as_bytes()));
    }
    if matches!(
        t.style,
        TransitionStyle::Wipe | TransitionStyle::Glitter | TransitionStyle::Fly | TransitionStyle::Push | TransitionStyle::Cover | TransitionStyle::Uncover
    ) {
        let di = match t.direction {
            TransitionDirection::None => Obj::name(b"None"),
            TransitionDirection::Degrees(deg) => Obj::Int(i64::from(deg)),
        };
        d.set("Di", di);
    }
    if t.style == TransitionStyle::Fly {
        if (t.scale - 1.0).abs() > f32::EPSILON {
            d.set("SS", real(t.scale as f64));
        }
        if t.opaque {
            d.set("B", Obj::Bool(true));
        }
    }
    d
}
