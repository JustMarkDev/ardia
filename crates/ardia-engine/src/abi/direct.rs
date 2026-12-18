use std::ffi::{CStr, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};

use parking_lot::RwLock;

use super::{
    AcEngineCall, AcEngineDispatch, Reply, SecretValue, ServiceArgs, ServiceCall, ServiceName,
    call_service_secret_for, decode_service_event, text_of,
};
use crate::events::EventBus;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::{SERVICE_SINK, install_service_sink, service_replies};

#[derive(Clone, Copy, Debug)]
pub(crate) enum ServiceRoute {
    Dispatch(AcEngineDispatch),
    Direct(AcEngineCall),
}

impl ServiceRoute {
    pub(super) unsafe fn invoke(self, call: ServiceCall<'_>) {
        match self {
            Self::Dispatch(dispatch) => unsafe { call.dispatch(dispatch) },
            Self::Direct(direct) => unsafe {
                direct(
                    call.profile.as_ptr(),
                    call.args.as_ptr(),
                    call.reply,
                    call.context,
                )
            },
        }
    }
}

pub(crate) fn call_service_secret(
    route: ServiceRoute,
    name: &ServiceName,
    profile_dir: &str,
    args: ServiceArgs,
) -> Reply<SecretValue> {
    call_service_secret_for(0, route, name, profile_dir, args)
}

pub(crate) struct ServiceSink {
    pub(super) bus: RwLock<Option<EventBus>>,
}

impl ServiceSink {
    pub(crate) fn attach(&self, bus: EventBus) {
        *self.bus.write() = Some(bus);
    }

    pub(crate) fn detach(&self) {
        *self.bus.write() = None;
    }

    pub(crate) fn context(&'static self) -> *mut c_void {
        self as *const Self as *mut c_void
    }

    fn deliver(&self, topic: &str, json: &str) {
        let bus = self.bus.read().clone();
        if let Some(bus) = bus {
            bus.publish(decode_service_event(topic, json));
        }
    }
}

pub(crate) unsafe extern "C" fn service_event(
    context: *mut c_void,
    topic: *const c_char,
    json: *const c_char,
) {
    if context.is_null() || topic.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let sink = unsafe { &*(context as *const ServiceSink) };
        let topic = unsafe { CStr::from_ptr(topic) }.to_string_lossy();
        let json = text_of(json).unwrap_or_else(|| "{}".into());
        sink.deliver(&topic, &json);
    }));
}
