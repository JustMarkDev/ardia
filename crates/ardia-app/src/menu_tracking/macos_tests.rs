use crate::control_scope::ControlScope;
use crate::menu_tracking::{
    install, is_tracking,
    tests::{observe_closes, test_coordinator},
};
use std::sync::atomic::Ordering;

#[test]
fn notification_center_begin_and_end_drive_tracking_synchronously() {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let _scope = ControlScope::isolated();
    let coordinator = test_coordinator();
    let (wakes, closed, _subscription) = observe_closes(&coordinator);
    install(&coordinator);

    let bar = NSObject::new();
    let popup = NSObject::new();
    let stranger = NSObject::new();
    let post = |name: &str, sender: &NSObject| unsafe {
        let center: Retained<AnyObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
        let name = NSString::from_str(name);
        let _: () = msg_send![&*center, postNotificationName: &*name, object: sender];
    };

    assert!(!is_tracking());
    post("NSMenuDidEndTrackingNotification", &bar);
    assert!(!is_tracking());

    post("NSMenuDidBeginTrackingNotification", &bar);
    assert!(is_tracking());
    post("NSMenuDidEndTrackingNotification", &stranger);
    assert!(is_tracking());
    post("NSMenuDidBeginTrackingNotification", &popup);
    post("NSMenuDidEndTrackingNotification", &popup);
    assert!(is_tracking());
    assert_eq!(closed.load(Ordering::Acquire), 0);
    assert_eq!(wakes.load(Ordering::Acquire), 0);

    post("NSMenuDidEndTrackingNotification", &bar);
    assert!(!is_tracking());
    assert_eq!(closed.load(Ordering::Acquire), 1);
    assert_eq!(wakes.load(Ordering::Acquire), 1);
}
