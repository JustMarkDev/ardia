use crate::common::World;
use ardia_state::Action;
use ardia_state::settings::SettingsPatch;

#[test]
fn remove_keeps_the_frame_while_the_menu_bar_is_shown_4778() {
    for layout in ["sidebar", "top"] {
        let mut world = World::new();
        let window = world.open();
        world.act(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("pageFrame", 4)
                .set("pageFrameZeroInFullScreen", true)
                .set("pageFrameZeroWhenTabsHidden", true)
                .set("autoHideTabs", false)
                .set("tabLayout", layout)
                .set("addressBar", "sidebar"),
            from_sync: false,
        });
        for tabs_hidden in [false, true] {
            if world.state.auto_hides_tabs(window.as_str()) != tabs_hidden {
                world.act(Action::ToggleSidebar {
                    window: window.clone(),
                });
            }
            assert_eq!(world.state.auto_hides_tabs(window.as_str()), tabs_hidden);
            assert_eq!(
                world.state.page_frame_inset_in(window.as_str(), false),
                4.0,
                "Remove keeps the configured frame outside full screen"
            );
            for menu_bar_shown in [false, true, false] {
                assert_eq!(
                    world.state.page_frame_inset_under_menu_bar(
                        window.as_str(),
                        true,
                        menu_bar_shown,
                    ),
                    if menu_bar_shown { 4.0 } else { 0.0 },
                    "Remove keeps the frame while the menu bar is shown: layout={layout}, tabs_hidden={tabs_hidden}, menu_bar_shown={menu_bar_shown}"
                );
            }
        }
        world.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("minimalismMode", true),
            from_sync: false,
        });
        assert_eq!(
            world
                .state
                .page_frame_inset_under_menu_bar(window.as_str(), true, true),
            0.0,
            "Minimalism still removes the frame while the menu bar is shown"
        );
    }
}
