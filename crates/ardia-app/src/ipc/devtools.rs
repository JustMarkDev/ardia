use serde_json::Value;

use super::{AppCoordinator, CONTROL_OFF, ControlError, platform};

impl AppCoordinator {
    pub(crate) fn read_devtools_endpoint(
        &self,
        connection: u64,
        done: impl FnOnce(Result<Value, ControlError>) + Send + 'static,
    ) {
        platform::read_devtools_endpoint(self, connection, done);
    }

    pub(super) fn read_devtools_endpoint_for_connection(
        &self,
        connection: u64,
        ticket: Option<crate::request_ticket::Ticket>,
        done: impl FnOnce(Result<Value, ControlError>) + Send + 'static,
    ) {
        use crate::control_methods::{
            DEVTOOLS_ENDPOINT_CALL, LEFT, endpoint_from_engine, endpoint_from_status,
        };
        if let Err(problem) = crate::request_ticket::check_write(ticket.as_ref()) {
            return done(Err(problem));
        }
        let Some(scope) = self.claim_control_token_scope(connection) else {
            return done(Err(ControlError::new("failed", LEFT)));
        };
        let Some(engine) = self.engine() else {
            return done(Err(ControlError::new(
                "failed",
                crate::control_methods::SERVER_OFF,
            )));
        };
        let secret = engine.call_service_secret(
            DEVTOOLS_ENDPOINT_CALL,
            "",
            zeroize::Zeroizing::new(crate::control_methods::endpoint_args(&scope).to_string()),
        );
        let weak = self.weak();
        self.spawn(async move {
            let granted = match &scope {
                crate::control_doorbell::TokenScope::Grant { id, .. } => Some(id.clone()),
                crate::control_doorbell::TokenScope::Server => None,
            };
            let read = match secret.await {
                Ok(reply) => endpoint_from_engine(reply.expose(), granted.as_deref()),
                Err(_) if granted.is_some() => Err(crate::control_methods::UNREADABLE),
                Err(_) => {
                    let Some(engine) = weak.upgrade().and_then(|c| c.engine()) else {
                        return done(Err(ControlError::new("failed", LEFT)));
                    };
                    match engine.call_service("ac_cli_control", "", "{}").await {
                        Ok(status) => endpoint_from_status(&status, std::process::id()),
                        Err(_) => Err(crate::control_methods::SERVER_OFF),
                    }
                }
            };
            let Some(coordinator) = weak.upgrade() else {
                return done(Err(ControlError::new("failed", LEFT)));
            };
            if !coordinator.program_control_on() {
                if let Some(id) = granted {
                    coordinator.revoke_devtools_grant(id);
                }
                return done(Err(ControlError::new("failed", CONTROL_OFF)));
            }
            if !coordinator.control_connection_live(connection) {
                if let Some(id) = granted {
                    coordinator.revoke_devtools_grant(id);
                }
                return done(Err(ControlError::new("failed", LEFT)));
            }
            if let Err(problem) = crate::request_ticket::check_write(ticket.as_ref()) {
                if let Some(id) = granted {
                    coordinator.revoke_devtools_grant(id);
                }
                return done(Err(problem));
            }
            done(read.map_err(|problem| ControlError::new("failed", problem)));
        });
    }
}
