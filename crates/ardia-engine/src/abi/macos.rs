use parking_lot::RwLock;

use super::{ServiceSink, service_event};
use crate::abi::{AcEngineSetEventSink, PendingRequests, SERVICE_REPLIES};
use crate::events::EventBus;

pub(crate) fn service_replies() -> &'static PendingRequests {
    &SERVICE_REPLIES
}

pub(crate) static SERVICE_SINK: ServiceSink = ServiceSink {
    bus: RwLock::new(None),
};

pub(crate) fn install_service_sink(set_sink: AcEngineSetEventSink, bus: EventBus) {
    SERVICE_SINK.attach(bus);
    unsafe { set_sink(Some(service_event), SERVICE_SINK.context()) };
}
