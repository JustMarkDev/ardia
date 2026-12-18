pub(super) use std::marker::PhantomData as Install;

#[cfg(test)]
#[path = "install.rs"]
mod install;
#[cfg(test)]
pub(crate) use install::WorkerActivity;

#[cfg(not(test))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WorkerActivity {
    #[default]
    Idle,
    Checking,
}
