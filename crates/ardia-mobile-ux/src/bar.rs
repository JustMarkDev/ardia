#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScrollDirection {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarPresentation {
    Expanded,
    Folded,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarSurfaceState {
    Normal,
    Failed,
    FindOpen,
    Fullscreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarFoldPolicy {
    Enabled,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BarFoldInput {
    pub policy: BarFoldPolicy,
    pub scroll_direction: ScrollDirection,
    pub surface: BarSurfaceState,
    pub pill_tapped: bool,
    pub at_top: bool,
}

#[must_use]
pub const fn bar_presentation(input: BarFoldInput) -> BarPresentation {
    match input.surface {
        BarSurfaceState::Fullscreen | BarSurfaceState::FindOpen => return BarPresentation::Hidden,
        BarSurfaceState::Failed => return BarPresentation::Expanded,
        BarSurfaceState::Normal => {}
    }
    if matches!(input.policy, BarFoldPolicy::Disabled) || input.pill_tapped || input.at_top {
        return BarPresentation::Expanded;
    }
    match input.scroll_direction {
        ScrollDirection::Down => BarPresentation::Folded,
        ScrollDirection::Up => BarPresentation::Expanded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input() -> BarFoldInput {
        BarFoldInput {
            policy: BarFoldPolicy::Enabled,
            scroll_direction: ScrollDirection::Down,
            surface: BarSurfaceState::Normal,
            pill_tapped: false,
            at_top: false,
        }
    }

    #[test]
    fn folds_when_scrolling_down_with_collapse_enabled() {
        assert_eq!(bar_presentation(base_input()), BarPresentation::Folded);
    }

    #[test]
    fn expands_when_scrolling_up() {
        let mut input = base_input();
        input.scroll_direction = ScrollDirection::Up;
        assert_eq!(bar_presentation(input), BarPresentation::Expanded);
    }

    #[test]
    fn hidden_takes_precedence_over_all_other_flags() {
        let mut fullscreen = base_input();
        fullscreen.surface = BarSurfaceState::Fullscreen;
        fullscreen.pill_tapped = true;
        fullscreen.at_top = true;
        fullscreen.policy = BarFoldPolicy::Disabled;
        assert_eq!(bar_presentation(fullscreen), BarPresentation::Hidden);

        let mut find_open = base_input();
        find_open.surface = BarSurfaceState::FindOpen;
        find_open.pill_tapped = true;
        assert_eq!(bar_presentation(find_open), BarPresentation::Hidden);
    }

    #[test]
    fn expands_when_collapse_disabled_failed_pill_tapped_or_at_top() {
        let mut disabled = base_input();
        disabled.policy = BarFoldPolicy::Disabled;
        assert_eq!(bar_presentation(disabled), BarPresentation::Expanded);

        let mut failed = base_input();
        failed.surface = BarSurfaceState::Failed;
        assert_eq!(bar_presentation(failed), BarPresentation::Expanded);

        let mut tapped = base_input();
        tapped.pill_tapped = true;
        assert_eq!(bar_presentation(tapped), BarPresentation::Expanded);

        let mut at_top = base_input();
        at_top.at_top = true;
        assert_eq!(bar_presentation(at_top), BarPresentation::Expanded);
    }
}
