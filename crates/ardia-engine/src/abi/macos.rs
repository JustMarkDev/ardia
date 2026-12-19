use super::direct::{ServiceSink, service_event};
use crate::abi::{AcEngineSetEventSink, SERVICE_REPLIES};
use crate::events::EventBus;
use crate::reply::PendingRequests;

pub(crate) fn service_replies() -> &'static PendingRequests {
    &SERVICE_REPLIES
}

pub(crate) static SERVICE_SINK: ServiceSink = ServiceSink::new();

pub(crate) fn install_service_sink(set_sink: AcEngineSetEventSink, bus: EventBus) {
    SERVICE_SINK.attach(bus);
    unsafe { set_sink(Some(service_event), SERVICE_SINK.context()) };
}
