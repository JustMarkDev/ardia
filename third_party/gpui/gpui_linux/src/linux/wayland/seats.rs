use std::{cell::RefCell, rc::Rc};

use wayland_client::protocol::wl_seat;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct SeatDevices {
    pub(crate) keyboard: bool,
    pub(crate) pointer: bool,
}

impl SeatDevices {
    pub(crate) fn of(capabilities: wl_seat::Capability) -> Self {
        Self {
            keyboard: capabilities.contains(wl_seat::Capability::Keyboard),
            pointer: capabilities.contains(wl_seat::Capability::Pointer),
        }
    }

    fn any(self) -> bool {
        self.keyboard || self.pointer
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct AdvertisedSeat<S> {
    global: u32,
    seat: S,
    devices: SeatDevices,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Seats<S> {
    advertised: Vec<AdvertisedSeat<S>>,
    owner: Option<u32>,
    held: SeatDevices,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SeatChange<S> {
    pub(crate) release: SeatDevices,
    pub(crate) keyboard_from: Option<S>,
    pub(crate) pointer_from: Option<S>,
}

impl<S> Default for Seats<S> {
    fn default() -> Self {
        Self {
            advertised: Vec::new(),
            owner: None,
            held: SeatDevices::default(),
        }
    }
}

impl<S: Clone + PartialEq> Seats<S> {
    pub(crate) fn add(&mut self, global: u32, seat: S) {
        self.advertised.push(AdvertisedSeat {
            global,
            seat,
            devices: SeatDevices::default(),
        });
    }

    pub(crate) fn remove(&mut self, global: u32) -> Option<(S, SeatChange<S>)> {
        let at = self
            .advertised
            .iter()
            .position(|advertised| advertised.global == global)?;
        let gone = self.advertised.remove(at);
        Some((gone.seat, self.settle()))
    }

    pub(crate) fn set_devices(&mut self, seat: &S, devices: SeatDevices) -> SeatChange<S> {
        if let Some(advertised) = self
            .advertised
            .iter_mut()
            .find(|advertised| advertised.seat == *seat)
        {
            advertised.devices = devices;
        }
        self.settle()
    }

    pub(crate) fn current(&self) -> Option<&S> {
        self.first_usable()
            .or_else(|| self.advertised.first())
            .map(|advertised| &advertised.seat)
    }

    fn first_usable(&self) -> Option<&AdvertisedSeat<S>> {
        self.advertised
            .iter()
            .find(|advertised| advertised.devices.any())
    }

    fn settle(&mut self) -> SeatChange<S> {
        let owner = self.first_usable().cloned();
        let global = owner.as_ref().map(|owner| owner.global);
        let wanted = owner
            .as_ref()
            .map_or_else(SeatDevices::default, |owner| owner.devices);
        let moved = global != self.owner;
        let held = std::mem::replace(&mut self.held, wanted);
        self.owner = global;
        let from = |wanted: bool, held: bool| {
            (wanted && (moved || !held))
                .then(|| owner.as_ref().map(|owner| owner.seat.clone()))
                .flatten()
        };
        SeatChange {
            release: SeatDevices {
                keyboard: held.keyboard && (moved || !wanted.keyboard),
                pointer: held.pointer && (moved || !wanted.pointer),
            },
            keyboard_from: from(wanted.keyboard, held.keyboard),
            pointer_from: from(wanted.pointer, held.pointer),
        }
    }
}

#[derive(Clone)]
pub struct CurrentSeat(Rc<RefCell<Option<wl_seat::WlSeat>>>);

impl CurrentSeat {
    pub(crate) fn new(seat: Option<wl_seat::WlSeat>) -> Self {
        Self(Rc::new(RefCell::new(seat)))
    }

    pub(crate) fn get(&self) -> Option<wl_seat::WlSeat> {
        self.0.borrow().clone()
    }

    pub(crate) fn replace(&self, seat: Option<wl_seat::WlSeat>) -> Option<wl_seat::WlSeat> {
        self.0.replace(seat)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashSet, VecDeque};

    use super::*;

    const NONE: SeatDevices = SeatDevices {
        keyboard: false,
        pointer: false,
    };
    const BOTH: SeatDevices = SeatDevices {
        keyboard: true,
        pointer: true,
    };

    #[derive(Clone, Copy, Debug)]
    enum Event {
        Added(u32),
        Removed(u32),
        Devices(u32, SeatDevices),
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
    struct Client {
        seats: Seats<u32>,
        keyboard: Option<u32>,
        pointer: Option<u32>,
    }

    impl Client {
        fn apply(&mut self, change: SeatChange<u32>) {
            for (held, release, from) in [
                (
                    &mut self.keyboard,
                    change.release.keyboard,
                    change.keyboard_from,
                ),
                (
                    &mut self.pointer,
                    change.release.pointer,
                    change.pointer_from,
                ),
            ] {
                if release {
                    assert!(held.take().is_some(), "released a device nobody held");
                }
                if let Some(seat) = from {
                    assert_eq!(held.replace(seat), None, "leaked the device held before");
                }
            }
        }

        fn after(&self, event: Event) -> Self {
            let mut next = self.clone();
            match event {
                Event::Added(global) => next.seats.add(global, global),
                Event::Removed(global) => {
                    let (seat, change) = next.seats.remove(global).expect("the seat was there");
                    assert_eq!(seat, global);
                    next.apply(change);
                }
                Event::Devices(global, devices) => {
                    let change = next.seats.set_devices(&global, devices);
                    next.apply(change);
                }
            }
            next
        }

        fn events(&self) -> Vec<Event> {
            let mut events = Vec::new();
            for global in 1..=3 {
                if self
                    .seats
                    .advertised
                    .iter()
                    .any(|seat| seat.global == global)
                {
                    events.push(Event::Removed(global));
                    for keyboard in [false, true] {
                        for pointer in [false, true] {
                            events.push(Event::Devices(global, SeatDevices { keyboard, pointer }));
                        }
                    }
                } else {
                    events.push(Event::Added(global));
                }
            }
            events
        }

        fn check(&self, trace: Event) {
            let listed = &self.seats.advertised;
            let owner = listed.iter().find(|seat| seat.devices != NONE);
            assert_eq!(
                self.keyboard,
                owner
                    .filter(|seat| seat.devices.keyboard)
                    .map(|seat| seat.global),
                "after {trace:?} the keyboard is not the first usable seat's: {self:?}"
            );
            assert_eq!(
                self.pointer,
                owner
                    .filter(|seat| seat.devices.pointer)
                    .map(|seat| seat.global),
                "after {trace:?} the pointer is not the first usable seat's: {self:?}"
            );
            assert_eq!(
                owner.is_some(),
                self.keyboard.is_some() || self.pointer.is_some(),
                "after {trace:?} a seat has input and the window hears none: {self:?}"
            );
            assert_eq!(
                self.seats.current().copied(),
                owner.or_else(|| listed.first()).map(|seat| seat.global),
                "after {trace:?} serials would name a seat that didn't send them: {self:?}"
            );
        }
    }

    #[test]
    fn every_order_of_seats_coming_and_going_leaves_input_with_the_first_usable_one() {
        let mut seen = HashSet::from([Client::default()]);
        let mut queue = VecDeque::from([Client::default()]);
        while let Some(client) = queue.pop_front() {
            for event in client.events() {
                let next = client.after(event);
                next.check(event);
                if seen.insert(next.clone()) {
                    queue.push_back(next);
                }
            }
        }
        let orders_of_seats_with_devices = 1 + 3 * 4 + 6 * 16 + 6 * 64;
        assert_eq!(seen.len(), orders_of_seats_with_devices);
    }

    #[test]
    fn virtual_seats_after_the_real_one_never_take_its_keyboard_or_pointer() {
        let mut client = Client::default();
        for seat in [1, 74, 75] {
            client.seats.add(seat, seat);
        }
        for seat in [1, 74, 75] {
            let change = client.seats.set_devices(&seat, BOTH);
            client.apply(change);
        }
        client = client.after(Event::Added(76));
        client = client.after(Event::Devices(76, BOTH));
        assert_eq!((client.keyboard, client.pointer), (Some(1), Some(1)));
    }

    #[test]
    fn announcing_the_same_devices_again_keeps_the_ones_held() {
        let mut seats = Seats::default();
        seats.add(1, 1);
        seats.set_devices(&1, BOTH);
        assert_eq!(
            seats.set_devices(&1, BOTH),
            SeatChange {
                release: NONE,
                keyboard_from: None,
                pointer_from: None,
            }
        );
    }
}
