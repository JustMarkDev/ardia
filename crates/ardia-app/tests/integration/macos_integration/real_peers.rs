use super::*;

struct RealPeers;

impl PeerSource for RealPeers {
    fn identify(&self, fd: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
        let token = ardia_app::control_peer::peer_token(fd)?;
        Some((ardia_app::control_peer::resolve(&token), token))
    }

    fn alive(&self, token: &PeerToken) -> bool {
        ardia_app::control_peer::alive(token)
    }
}

#[test]
fn macos_nc_reaching_the_socket_is_named_by_its_signature_and_only_ever_let_in_once() {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let rig = Rig::new(Policy::default());
    rig.app.set_control_peers(Arc::new(RealPeers));
    let mut nc = Command::new("/usr/bin/nc")
        .arg("-U")
        .arg(rig.dir.path().join("ArdiaControl.sock"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("nc");
    let mut stdin = nc.stdin.take().expect("stdin");
    writeln!(stdin, r#"{{"id":1,"method":"status"}}"#).expect("write");
    let question = rig.question();
    println!(
        "real /usr/bin/nc -U: name {}, identifier {}, {}, offered {:?}",
        question.name,
        question.identifier,
        question.signed_by,
        question.titles()
    );
    assert_eq!(question.name, "nc");
    assert_eq!(question.identifier, "com.apple.nc");
    assert_eq!(question.signed_by, "Part of macOS, signed by Apple");
    assert!(!question.remember);
    allow_once(&rig, &question);
    let mut stdout = nc.stdout.take().expect("stdout");
    let (send, got) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while stdout.read(&mut byte).unwrap_or(0) == 1 && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        let _ = send.send(serde_json::from_slice::<Value>(&line).ok());
    });
    let reply = rig.reply(&got).expect("a reply");
    drop(stdin);
    let _ = nc.kill();
    let _ = nc.wait();
    assert!(reply["result"].is_object(), "{reply}");
    assert!(load(rig.file(), now_seconds()).entries.is_empty());
}

#[test]
fn ardia_itself_gets_in_through_the_real_peer_check() {
    let rig = Rig::new(Policy::for_launch(false, None));
    rig.app.set_control_peers(Arc::new(SystemPeerProbe));
    let got = rig.ask_status();
    assert!(rig.reply(&got).expect("a reply")["result"].is_object());
}

struct SystemPeerProbe;

impl PeerSource for SystemPeerProbe {
    fn identify(&self, fd: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
        let token = ardia_app::control_peer::peer_token(fd)?;
        let peer = ardia_app::control_peer::resolve(&token);
        assert_eq!(token.pid(), std::process::id() as i32);
        assert!(
            peer.cdhash.is_some(),
            "the test binary is identified by its code hash"
        );
        Some((peer, token))
    }

    fn alive(&self, token: &PeerToken) -> bool {
        ardia_app::control_peer::alive(token)
    }
}
