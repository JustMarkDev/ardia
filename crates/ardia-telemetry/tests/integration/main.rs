pub(crate) static SERIAL: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

mod boundary;
mod consent;
mod fixed_bugs_telemetry_props;
mod old_schema;
