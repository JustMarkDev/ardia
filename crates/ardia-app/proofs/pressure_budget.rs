#![cfg(kani)]

pub mod system_state {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum MemoryPressure {
        #[default]
        Normal,
        Warning,
        Critical,
    }
}

include!("../src/tab_lifecycle/pressure_budget.rs");
