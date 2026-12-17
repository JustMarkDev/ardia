use parking_lot::RwLock;

use super::{AcEngineSetEventSink, PendingRequests, SERVICE_REPLIES, ServiceSink, service_event};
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
