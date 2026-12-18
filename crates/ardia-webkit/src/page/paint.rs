#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaintMark {
    showing: u64,
    painted: u64,
}

impl PaintMark {
    pub fn hidden(&mut self) {
        self.showing += 1;
    }

    pub fn shown(&mut self) -> u64 {
        self.showing += 1;
        self.showing
    }

    pub fn presented(&mut self, showing: u64) {
        if showing == self.showing {
            self.painted = showing;
        }
    }

    pub fn frame(self, widget_hidden: bool) -> ardia_engine::PageFrame {
        ardia_engine::PageFrame {
            mark: self.painted,
            widget_hidden,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PaintMark;
    fn painted_and_hidden() -> PaintMark {
        let mut mark = PaintMark::default();
        let showing = mark.shown();
        mark.presented(showing);
        mark.hidden();
        mark
    }

    #[test]
    fn a_hidden_web_view_reports_a_new_mark_only_after_it_presents_again() {
        let mut mark = painted_and_hidden();
        let cold = mark.frame(true);
        assert!(cold.widget_hidden);
        let showing = mark.shown();
        assert_eq!(mark.frame(false).mark, cold.mark, "shown but not drawn");
        mark.presented(showing);
        assert_ne!(mark.frame(false).mark, cold.mark, "drawn after showing");
        let drawn = mark.frame(false).mark;
        mark.hidden();
        assert_eq!(mark.frame(true).mark, drawn, "hiding keeps the last mark");
    }

    #[test]
    fn a_presentation_armed_before_the_view_was_hidden_never_counts_as_its_next_paint() {
        let mut mark = painted_and_hidden();
        let before = mark.frame(true).mark;
        let stale = mark.shown();
        mark.hidden();
        mark.presented(stale);
        assert_eq!(mark.frame(true).mark, before);
        let showing = mark.shown();
        mark.presented(stale);
        assert_eq!(mark.frame(false).mark, before);
        mark.presented(showing);
        assert_ne!(mark.frame(false).mark, before);
    }
}
