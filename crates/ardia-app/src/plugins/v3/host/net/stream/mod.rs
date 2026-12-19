#[cfg(unix)]
pub(crate) mod unix;
#[cfg(not(unix))]
#[path = "unsupported.rs"]
mod unix;

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::super::process::decode;
use super::dial::dial;
use super::{
    CONNECT_TIMEOUT, Handle, MODULE, Open, PluginCtx, READ_CHUNK, SOCKET_POLL, STOPPED, close,
    options_arg,
};
use unix::unix_stream;

type StreamParts = (
    Box<dyn Read + Send>,
    Box<dyn Write + Send>,
    Box<dyn Fn() + Send>,
);

pub(super) fn open_stream(
    ctx: &Arc<PluginCtx>,
    open: &Arc<Open>,
    args: &[Value],
) -> Result<Value, String> {
    let options = options_arg(args, 0);
    let (reader, writer, shutdown): StreamParts = match (
        options.get("path").and_then(Value::as_str),
        options.get("host").and_then(Value::as_str),
    ) {
        (Some(path), _) => unix_stream(
            path,
            ctx.storage_dir.parent().and_then(std::path::Path::parent),
            Instant::now() + CONNECT_TIMEOUT,
            &|| !ctx.alive(),
        )?,
        (None, Some(host)) => {
            let port = options
                .get("port")
                .and_then(Value::as_u64)
                .filter(|port| (1..=65535).contains(port))
                .ok_or("port must be 1 to 65535")? as u16;
            let stream = dial(
                host,
                port,
                Instant::now() + CONNECT_TIMEOUT,
                &open.dials,
                &|| !ctx.alive(),
            )?;
            stream.set_read_timeout(Some(SOCKET_POLL)).ok();
            let writer = stream.try_clone().map_err(|error| error.to_string())?;
            let control = stream.try_clone().map_err(|error| error.to_string())?;
            (
                Box::new(stream),
                Box::new(writer),
                Box::new(move || {
                    let _ = control.shutdown(std::net::Shutdown::Both);
                }),
            )
        }
        (None, None) => return Err("connect needs { host, port } or { path }".into()),
    };
    let stop = Arc::new(AtomicBool::new(false));
    let id = open.add(Handle::Stream {
        writer: Arc::new(Mutex::new(writer)),
        stop: Arc::clone(&stop),
        shutdown,
    })?;
    let kept = Arc::clone(open);
    let base64_mode = options.get("encoding").and_then(Value::as_str) == Some("base64");
    let started = ctx.spawn_thread("socket", move |ctx| {
        let mut reader = reader;
        let mut buffer = vec![0u8; READ_CHUNK];
        let mut carry = Vec::new();
        while !stop.load(Ordering::Acquire) && ctx.alive() {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    let data = if base64_mode {
                        base64::engine::general_purpose::STANDARD.encode(&buffer[..read])
                    } else {
                        decode(&mut carry, &buffer[..read])
                    };
                    let flowing = || !stop.load(Ordering::Acquire);
                    if !ctx.emit_waiting(
                        MODULE,
                        "data",
                        &json!({ "id": id, "data": data }),
                        &flowing,
                    ) {
                        break;
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => break,
            }
        }
        if let Some(handle) = kept.remove(id) {
            close(handle, true);
        }
        ctx.emit_waiting(MODULE, "closed", &json!({ "id": id }), &|| true);
    });
    if !started {
        if let Some(handle) = open.remove(id) {
            close(handle, true);
        }
        return Err(STOPPED.into());
    }
    Ok(json!({ "id": id }))
}

fn resolved_socket_path(path: &std::path::Path) -> std::path::PathBuf {
    if let Ok(real) = std::fs::canonicalize(path) {
        return real;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(real_parent) = std::fs::canonicalize(parent)
    {
        return real_parent.join(name);
    }
    path.to_path_buf()
}

fn validated_unix_socket_path(path: &str) -> Result<std::path::PathBuf, String> {
    if path.is_empty() || path.contains('\0') {
        return Err("socket path isn't valid".into());
    }
    Ok(resolved_socket_path(std::path::Path::new(path)))
}

pub fn unix_socket_refusal(path: &str, _data_dir: Option<&std::path::Path>) -> Option<String> {
    validated_unix_socket_path(path).err()
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::send_on;
    use std::net::TcpStream;

    #[test]
    fn a_tcp_connection_streams_data_both_ways() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut got = [0u8; 4];
            stream.read_exact(&mut got).unwrap();
            stream.write_all(&got).unwrap();
        });
        let open = Open::default();
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let writer = stream.try_clone().unwrap();
        let id = open
            .add(Handle::Stream {
                writer: Arc::new(Mutex::new(Box::new(writer))),
                stop: Arc::new(AtomicBool::new(false)),
                shutdown: Box::new(|| {}),
            })
            .unwrap();
        send_on(&open, &[json!(id), json!("ping")]).unwrap();
        let mut echoed = [0u8; 4];
        let mut reader = stream;
        reader.read_exact(&mut echoed).unwrap();
        assert_eq!(&echoed, b"ping");
        server.join().unwrap();
        assert_eq!(open.close_all(), 1);
        assert!(send_on(&open, &[json!(id), json!("x")]).is_err());
    }

    #[test]
    fn unix_socket_validation_only_rejects_empty_and_nul_paths() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let control = data_dir.join(crate::control_protocol::SOCKET_NAME);
        std::fs::write(&control, b"").unwrap();
        assert_eq!(
            unix_socket_refusal(control.to_str().unwrap(), Some(&data_dir)),
            None
        );
        assert!(unix_socket_refusal("", Some(&data_dir)).is_some());
        assert!(unix_socket_refusal("\0abstract", Some(&data_dir)).is_some());
        let external = dir.path().join("plugin-helper.sock");
        assert_eq!(
            unix_socket_refusal(external.to_str().unwrap(), Some(&data_dir)),
            None
        );
    }
}
