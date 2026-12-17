use std::sync::Arc;

use super::bundle;

#[test]
fn the_decoder_keeps_a_real_icns_and_rejects_a_bare_header() {
    let real = std::fs::read(
        "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericApplicationIcon.icns",
    )
    .unwrap();
    assert!(bundle::icns_decodes(&real));
    assert!(!bundle::icns_decodes(b"icns\0\0\0\x08"));
    assert!(!bundle::icns_decodes(b"icnsGOOD but not an icon"));
}

#[test]
fn a_change_to_the_icon_style_reaches_the_watcher() {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    use std::sync::atomic::Ordering;
    let suite = NSString::from_str(&format!("dev.ardia.w130.iconstyle.{}", std::process::id()));
    let alloc: objc2::rc::Allocated<AnyObject> =
        unsafe { msg_send![class!(NSUserDefaults), alloc] };
    let defaults: Retained<AnyObject> = unsafe { msg_send![alloc, initWithSuiteName: &*suite] };
    let watcher = super::observe_icon_style(&defaults).expect("a watcher");
    let before = super::ICON_STYLE_CHANGES.load(Ordering::Relaxed);
    let key = NSString::from_str(super::ICON_THEME_KEY);
    let tinted = NSString::from_str("TintedDark");
    let _: () = unsafe { msg_send![&*defaults, setObject: &*tinted, forKey: &*key] };
    let after = super::ICON_STYLE_CHANGES.load(Ordering::Relaxed);
    let _: () = unsafe { msg_send![&*defaults, removeObserver: &*watcher, forKeyPath: &*key] };
    let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*key] };
    let _: () = unsafe { msg_send![&*defaults, removePersistentDomainForName: &*suite] };
    assert!(
        after > before,
        "switching to Tinted reaches the watcher at once"
    );
}

#[test]
fn a_light_or_dark_switch_reaches_the_watcher() {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{AnyThread, class, msg_send};
    use objc2_foundation::NSString;
    use std::sync::atomic::Ordering;
    let center: Retained<AnyObject> = unsafe { msg_send![class!(NSNotificationCenter), new] };
    let watcher: Retained<super::IconStyleWatcher> =
        unsafe { msg_send![super::IconStyleWatcher::alloc(), init] };
    super::observe_appearance(&center, &watcher);
    let before = super::APPEARANCE_CHANGES.load(Ordering::Relaxed);
    let name = NSString::from_str(super::INTERFACE_THEME_CHANGED);
    let _: () = unsafe {
        msg_send![&*center, postNotificationName: &*name, object: std::ptr::null::<AnyObject>()]
    };
    let after = super::APPEARANCE_CHANGES.load(Ordering::Relaxed);
    let _: () = unsafe { msg_send![&*center, removeObserver: &*watcher] };
    assert!(
        after > before,
        "a light or dark switch redraws the Dock icon"
    );
}

fn forget_defaults(keys: &[String]) {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    let defaults: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] };
    if let Some(defaults) = defaults {
        for key in keys {
            let key = NSString::from_str(key);
            let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*key] };
        }
    }
}

#[test]
fn a_pick_made_under_tinted_replaces_a_finder_icon_after_a_relaunch() {
    use crate::bundle_icon::{IconProbe, pick_key};
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Picked.app");
    std::fs::create_dir_all(&bundle).unwrap();
    let pid = std::process::id();
    let users_key = format!("ACAppIconWritten.TestUsersIcon.{pid}");
    let ours_key = format!("ACAppIconWritten.TestPickedUnderTinted.{pid}");
    let keys = [users_key.clone(), ours_key.clone(), pick_key(&bundle)];
    forget_defaults(&keys);

    let users = bundle::test_writer(bundle.clone(), users_key);
    users
        .sync("noir", Some("noir"))
        .expect("sync starts")
        .join()
        .unwrap();
    let IconProbe::Valid(users_icon) = bundle::probe(&bundle) else {
        panic!("the stand-in for the user's Finder icon was written");
    };

    let picked = bundle::test_writer(bundle.clone(), ours_key.clone());
    let worker = picked.sync("default", Some("plum")).expect("sync starts");
    assert_eq!(
        bundle::test_writer(bundle.clone(), ours_key.clone())
            .waiting_pick()
            .map(|pick| pick.id),
        Some("plum".into()),
        "the pick is stored before its sync runs, so a quit right after keeps it"
    );
    worker.join().unwrap();
    assert_eq!(
        picked.waiting_pick().map(|pick| pick.id),
        Some("plum".into())
    );
    assert_eq!(picked.state_now("default"), "other");
    assert_eq!(bundle::probe(&bundle), IconProbe::Valid(users_icon.clone()));
    drop(picked);

    let relaunched = bundle::test_writer(bundle.clone(), ours_key.clone());
    assert_eq!(
        relaunched.waiting_pick().map(|pick| pick.id),
        Some("plum".into())
    );
    relaunched
        .sync("plum", None)
        .expect("sync starts")
        .join()
        .unwrap();
    let state = relaunched.state_now("plum");
    let left = bundle::test_writer(bundle.clone(), ours_key).waiting_pick();
    forget_defaults(&keys);
    assert_eq!(state, "picked");
    assert_ne!(bundle::probe(&bundle), IconProbe::Valid(users_icon));
    assert_eq!(left, None);
}

#[test]
fn a_repair_never_clears_a_finder_icon_set_after_the_probe() {
    use crate::bundle_icon::{IconProbe, Planned, set_custom_icon_flag};
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Raced.app");
    std::fs::create_dir_all(&bundle).unwrap();
    set_custom_icon_flag(&bundle);
    let planned = Planned {
        probe: bundle::probe(&bundle),
        identity: crate::bundle_icon::icon_identity(&bundle),
    };
    assert_eq!(planned.probe, IconProbe::BareFlag);
    let pid = std::process::id();
    let users_key = format!("ACAppIconWritten.TestRacedUsers.{pid}");
    let ours_key = format!("ACAppIconWritten.TestRacedOurs.{pid}");
    let users = bundle::test_writer(bundle.clone(), users_key.clone());
    users
        .sync("noir", Some("noir"))
        .expect("sync starts")
        .join()
        .unwrap();
    let users_icon = bundle::probe(&bundle);
    let ours = bundle::test_disk(bundle.clone(), ours_key.clone());
    let refused = ours.set_icon(&ours.exclusive(), None, &planned);
    forget_defaults(&[users_key, ours_key, crate::bundle_icon::pick_key(&bundle)]);
    assert!(matches!(users_icon, IconProbe::Valid(_)));
    assert!(!refused);
    assert_eq!(bundle::probe(&bundle), users_icon);
}

#[test]
fn a_bare_flag_repair_refuses_once_finder_starts_an_icon_file() {
    use crate::bundle_icon::{IconProbe, Planned, custom_icon_path, set_custom_icon_flag};
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Installing.app");
    std::fs::create_dir_all(&bundle).unwrap();
    set_custom_icon_flag(&bundle);
    let planned = Planned {
        probe: bundle::probe(&bundle),
        identity: crate::bundle_icon::icon_identity(&bundle),
    };
    assert_eq!(planned.probe, IconProbe::BareFlag);
    std::fs::write(custom_icon_path(&bundle), []).unwrap();
    let key = format!("ACAppIconWritten.TestInstalling.{}", std::process::id());
    let disk = bundle::test_disk(bundle.clone(), key);
    let cleared = disk.set_icon(&disk.exclusive(), None, &planned);
    assert!(!cleared);
    assert!(custom_icon_path(&bundle).exists());
    assert!(crate::bundle_icon::has_custom_icon_flag(&bundle));
}

#[test]
fn a_custom_icon_flag_left_without_its_icon_is_cleared_at_launch() {
    use crate::bundle_icon::{IconProbe, has_custom_icon_flag, set_custom_icon_flag};
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Flagged.app");
    std::fs::create_dir_all(&bundle).unwrap();
    set_custom_icon_flag(&bundle);
    assert_eq!(bundle::probe(&bundle), IconProbe::BareFlag);
    let key = format!("ACAppIconWritten.TestFlagOnly.{}", std::process::id());
    let writer = bundle::test_writer(bundle.clone(), key.clone());
    writer
        .sync("default", None)
        .expect("sync starts")
        .join()
        .unwrap();
    forget_defaults(&[key]);
    assert_eq!(writer.state_now("default"), "default");
    assert!(!has_custom_icon_flag(&bundle));
    assert_eq!(bundle::probe(&bundle), IconProbe::None);
}

#[test]
fn a_launch_on_default_leaves_the_users_finder_icon_and_takes_back_only_ardias() {
    use crate::bundle_icon::{pick_key, set_custom_icon_flag};
    use crate::dock_default::DefaultDock;
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Customised.app");
    std::fs::create_dir_all(&bundle).unwrap();
    let pid = std::process::id();
    let users_key = format!("ACAppIconWritten.TestCustomisedUsers.{pid}");
    let ours_key = format!("ACAppIconWritten.TestCustomisedOurs.{pid}");
    let keys = [users_key.clone(), ours_key.clone(), pick_key(&bundle)];
    forget_defaults(&keys);
    let ours = bundle::test_disk(bundle.clone(), ours_key.clone());
    let before = DefaultDock::of_bundle(&bundle, &ours.written(), bundle::icns_decodes);

    bundle::test_writer(bundle.clone(), users_key)
        .sync("noir", Some("noir"))
        .expect("sync starts")
        .join()
        .unwrap();
    let users = DefaultDock::of_bundle(&bundle, &ours.written(), bundle::icns_decodes);

    bundle::test_writer(bundle.clone(), ours_key)
        .sync("plum", Some("plum"))
        .expect("sync starts")
        .join()
        .unwrap();
    let ardias = DefaultDock::of_bundle(&bundle, &ours.written(), bundle::icns_decodes);

    let flagged = dir.path().join("Flagged.app");
    std::fs::create_dir_all(&flagged).unwrap();
    set_custom_icon_flag(&flagged);
    let bare_flag = DefaultDock::of_bundle(&flagged, &ours.written(), bundle::icns_decodes);

    let broken = dir.path().join("BrokenIcns.app");
    std::fs::create_dir_all(&broken).unwrap();
    let icon = crate::bundle_icon::custom_icon_path(&broken);
    std::fs::write(&icon, []).unwrap();
    let mut fork = icon.into_os_string();
    fork.push("/..namedfork/rsrc");
    std::fs::write(fork, b"....icnsBAD.....icns").unwrap();
    let broken_icns = DefaultDock::of_bundle(&broken, &[], bundle::icns_decodes);
    forget_defaults(&keys);
    assert_eq!(before, DefaultDock::Reset);
    assert_eq!(users, DefaultDock::LeaveUsersIcon);
    assert_eq!(ardias, DefaultDock::BundleArtwork);
    assert_eq!(bare_flag, DefaultDock::BundleArtwork);
    assert_eq!(broken_icns, DefaultDock::BundleArtwork);
}

#[test]
fn concurrent_macos_bundle_icon_writes_serialize_without_crashing() {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let dir = tempfile::tempdir().unwrap();
    let pid = std::process::id();
    let keys: Vec<String> = (0..3)
        .map(|i| format!("ACAppIconWritten.TestConcurrent.{pid}.{i}"))
        .collect();
    let paths: Vec<std::path::PathBuf> = (0..3)
        .map(|i| {
            let p = dir.path().join(format!("Bundle{i}.app"));
            std::fs::create_dir_all(&p).unwrap();
            p
        })
        .collect();
    let writers: Vec<Arc<crate::bundle_icon::BundleIconWriter>> = paths
        .iter()
        .zip(keys.iter())
        .map(|(p, k)| bundle::test_writer(p.clone(), k.clone()))
        .collect();

    let sequence = ["midnight", "daylight", "plum", "default", "ocean", "noir"];
    let workers: Vec<std::thread::JoinHandle<()>> = std::thread::scope(|scope| {
        let issuers: Vec<_> = writers
            .iter()
            .map(|writer| {
                scope.spawn(move || {
                    sequence
                        .iter()
                        .map(|id| Arc::clone(writer).sync(id, Some(id)).expect("sync starts"))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut workers = Vec::new();
        for issuer in issuers {
            workers.extend(issuer.join().unwrap());
        }
        workers
    });
    for worker in workers {
        worker.join().unwrap();
    }

    for (writer, path) in writers.iter().zip(paths.iter()) {
        assert_eq!(writer.state_now("noir"), "picked");
        assert!(matches!(
            bundle::probe(path),
            crate::bundle_icon::IconProbe::Valid(_)
        ));
    }

    let mut damaged_keys = Vec::new();
    for (shown, chosen) in [("default", false), ("noir", true)] {
        let damaged = dir.path().join(format!("Damaged-{shown}.app"));
        std::fs::create_dir_all(&damaged).unwrap();
        let icon_file = crate::bundle_icon::custom_icon_path(&damaged);
        std::fs::write(&icon_file, b"").unwrap();
        let mut rsrc = icon_file.into_os_string();
        rsrc.push("/..namedfork/rsrc");
        let mut empty_fork = vec![0u8; 286];
        empty_fork[0..4].copy_from_slice(&256u32.to_be_bytes());
        empty_fork[4..8].copy_from_slice(&256u32.to_be_bytes());
        empty_fork[12..16].copy_from_slice(&30u32.to_be_bytes());
        empty_fork[256 + 24..256 + 26].copy_from_slice(&28u16.to_be_bytes());
        empty_fork[256 + 26..256 + 28].copy_from_slice(&30u16.to_be_bytes());
        empty_fork[256 + 28..256 + 30].copy_from_slice(&(-1i16).to_be_bytes());
        std::fs::write(&rsrc, &empty_fork).unwrap();
        assert_eq!(
            bundle::probe(&damaged),
            crate::bundle_icon::IconProbe::Damaged
        );

        let damaged_key = format!("ACAppIconWritten.TestDamaged.{pid}.{shown}");
        let damaged_writer = bundle::test_writer(damaged.clone(), damaged_key.clone());
        damaged_keys.push(damaged_key);
        damaged_writer
            .sync(shown, chosen.then_some(shown))
            .expect("sync starts")
            .join()
            .unwrap();
        let settled = if chosen { "picked" } else { "default" };
        assert_eq!(damaged_writer.state_now(shown), settled);
        let probed = bundle::probe(&damaged);
        if chosen {
            assert!(matches!(probed, crate::bundle_icon::IconProbe::Valid(_)));
        } else {
            assert_eq!(probed, crate::bundle_icon::IconProbe::None);
        }
    }

    let defaults: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] };
    if let Some(defaults) = defaults {
        for key in keys.iter().chain(damaged_keys.iter()) {
            let k = NSString::from_str(key);
            let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*k] };
        }
    }
}
