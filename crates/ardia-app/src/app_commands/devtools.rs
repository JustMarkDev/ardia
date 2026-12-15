use ardia_state::TabId;
use ardia_ui::{DevToolsPanel, DevToolsTool};

use super::{AppCoordinator, InspectorPanel, show_web_inspector};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolStep {
    Close,
    Show(&'static str),
    TogglePicker,
}

fn devtools_tool_step(tool: DevToolsTool, open: bool, shown: Option<DevToolsTool>) -> ToolStep {
    match tool {
        DevToolsTool::Inspect => ToolStep::TogglePicker,
        DevToolsTool::Console | DevToolsTool::Network if open && shown == Some(tool) => {
            ToolStep::Close
        }
        DevToolsTool::Console => ToolStep::Show("console"),
        DevToolsTool::Network => ToolStep::Show("network"),
    }
}

impl AppCoordinator {
    pub(crate) fn devtools_changed(&self, tab: &TabId, open: bool) {
        let mut bridge = self.bridge.lock();
        let engine = &mut bridge.runtime_mut(tab).engine;
        engine.devtools_open = open;
        if !open {
            engine.devtools_tool = None;
        }
    }

    pub fn devtools_open(&self, tab: &TabId) -> bool {
        self.bridge.lock().runtime(tab).engine.devtools_open
    }

    pub(crate) fn toggle_devtools(&self, tab: TabId) {
        if self.runs_in_webkit(&tab) {
            let _ = show_web_inspector(&tab, InspectorPanel::Toggle);
            return;
        }
        let open = self.devtools_open(&tab);
        self.with_engine_tab(&tab, "toggle DevTools", |engine, id| {
            if open {
                engine.close_devtools(id)?;
                self.bridge.lock().runtime_mut(&tab).engine.devtools_tool = None;
                Ok(())
            } else {
                engine.show_devtools(id)
            }
        });
    }

    pub(crate) fn run_devtools_tool(&self, tab: &TabId, tool: DevToolsTool) -> Result<(), String> {
        if self.runs_in_webkit(tab) {
            return show_web_inspector(
                tab,
                match tool {
                    DevToolsTool::Console => InspectorPanel::Console,
                    DevToolsTool::Network => InspectorPanel::Toggle,
                    DevToolsTool::Inspect => InspectorPanel::Inspect,
                },
            );
        }
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            return Err("the page isn't open in the engine".into());
        };
        let step = {
            let bridge = self.bridge.lock();
            let state = &bridge.runtime(tab).engine;
            devtools_tool_step(tool, state.devtools_open, state.devtools_tool)
        };
        let shown = match step {
            ToolStep::Close => {
                engine
                    .close_devtools(engine_tab)
                    .map_err(|e| e.to_string())?;
                None
            }
            ToolStep::Show(panel) => {
                engine
                    .show_devtools_panel(engine_tab, panel)
                    .map_err(|e| e.to_string())?;
                Some(tool)
            }
            ToolStep::TogglePicker => return self.show_devtools_for(tab, DevToolsPanel::Inspect),
        };
        self.bridge.lock().runtime_mut(tab).engine.devtools_tool = shown;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devtools_tool_step_switches_panels_and_closes_only_the_selected_one() {
        use DevToolsTool::{Console, Inspect, Network};
        use ToolStep::{Close, Show, TogglePicker};

        assert_eq!(
            devtools_tool_step(Network, true, Some(Console)),
            Show("network")
        );
        assert_eq!(
            devtools_tool_step(Console, true, Some(Network)),
            Show("console")
        );
        for (tool, panel) in [(Console, "console"), (Network, "network")] {
            assert_eq!(devtools_tool_step(tool, false, Some(tool)), Show(panel));
            assert_eq!(devtools_tool_step(tool, true, None), Show(panel));
            assert_eq!(devtools_tool_step(tool, true, Some(tool)), Close);
        }
        assert_eq!(
            devtools_tool_step(Inspect, true, Some(Console)),
            TogglePicker
        );
    }
}
