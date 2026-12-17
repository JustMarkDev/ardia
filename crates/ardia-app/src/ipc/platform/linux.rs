use super::AppCoordinator;

pub(in crate::ipc) fn refuses_launch_only(
    app: &AppCoordinator,
    connection: u64,
    method: &str,
) -> bool {
    !crate::launch_open::opens_launch_links(method)
        && app.control_connection_launch_only(connection)
}
