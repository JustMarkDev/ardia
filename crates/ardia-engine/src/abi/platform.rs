use crate::abi::{AcEngineDispatch, ServiceCall};

#[derive(Clone, Copy, Debug)]
pub(crate) enum ServiceRoute {
    Dispatch(AcEngineDispatch),
}

impl ServiceRoute {
    pub(crate) unsafe fn invoke(self, call: ServiceCall<'_>) {
        let Self::Dispatch(dispatch) = self;
        unsafe { call.dispatch(dispatch) };
    }
}
