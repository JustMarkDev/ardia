use serde_json::{Value, json};

use super::{AppCoordinator, ControlError};

pub(in crate::ipc) fn read_devtools_endpoint(
    app: &AppCoordinator,
    connection: u64,
    done: impl FnOnce(Result<Value, ControlError>) + Send + 'static,
) {
    let ticket = crate::request_ticket::current();
    if connection != 0 {
        use crate::control_methods::{DEVTOOLS_REVOKE_CALL, LEFT, SERVER_OFF, UNREADABLE};

        let Some(engine) = app.engine() else {
            return done(Err(ControlError::new("failed", SERVER_OFF)));
        };
        let probe = engine.call_service(
            DEVTOOLS_REVOKE_CALL,
            "",
            &json!({"grant": crate::control_doorbell::token_grant_for_connection(0)}).to_string(),
        );
        let weak = app.weak();
        app.spawn(async move {
            let can_revoke = probe.await.is_ok_and(|reply| {
                reply.get("revoked").and_then(Value::as_bool) == Some(false)
                    && reply.get("closed").and_then(Value::as_i64) == Some(0)
            });
            if !can_revoke {
                return done(Err(ControlError::new("failed", UNREADABLE)));
            }
            let Some(coordinator) = weak.upgrade() else {
                return done(Err(ControlError::new("failed", LEFT)));
            };
            coordinator.read_devtools_endpoint_for_connection(connection, ticket, done);
        });
        return;
    }
    app.read_devtools_endpoint_for_connection(connection, ticket, done);
}
