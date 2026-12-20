use crate::epoch::{EngineEpoch, EpochFence};
use crate::wire::{Cursor, DecodeError, Out};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceHandle {
    MacOsCaContext {
        context_id: u32,
        width: u32,
        height: u32,
        scale_bits: u32,
    },
    WindowsDxgiHandle {
        shared_handle: u64,
        adapter_luid: u64,
        width: u32,
        height: u32,
        scale_bits: u32,
    },
    LinuxDmaBuf {
        fourcc: u32,
        modifier: u64,
        width: u32,
        height: u32,
        stride: u32,
        offset: u32,
        scale_bits: u32,
    },
}

const TAG_MAC: u8 = 1;
const TAG_WINDOWS: u8 = 2;
const TAG_LINUX: u8 = 3;

impl SurfaceHandle {
    pub fn size(&self) -> (u32, u32) {
        match *self {
            SurfaceHandle::MacOsCaContext { width, height, .. }
            | SurfaceHandle::WindowsDxgiHandle { width, height, .. }
            | SurfaceHandle::LinuxDmaBuf { width, height, .. } => (width, height),
        }
    }

    pub fn scale(&self) -> f32 {
        match *self {
            SurfaceHandle::MacOsCaContext { scale_bits, .. }
            | SurfaceHandle::WindowsDxgiHandle { scale_bits, .. }
            | SurfaceHandle::LinuxDmaBuf { scale_bits, .. } => f32::from_bits(scale_bits),
        }
    }

    pub(crate) fn encode(&self, out: &mut Out) {
        match *self {
            SurfaceHandle::MacOsCaContext {
                context_id,
                width,
                height,
                scale_bits,
            } => {
                out.u8(TAG_MAC)
                    .u32(context_id)
                    .u32(width)
                    .u32(height)
                    .u32(scale_bits);
            }
            SurfaceHandle::WindowsDxgiHandle {
                shared_handle,
                adapter_luid,
                width,
                height,
                scale_bits,
            } => {
                out.u8(TAG_WINDOWS)
                    .u64(shared_handle)
                    .u64(adapter_luid)
                    .u32(width)
                    .u32(height)
                    .u32(scale_bits);
            }
            SurfaceHandle::LinuxDmaBuf {
                fourcc,
                modifier,
                width,
                height,
                stride,
                offset,
                scale_bits,
            } => {
                out.u8(TAG_LINUX)
                    .u32(fourcc)
                    .u64(modifier)
                    .u32(width)
                    .u32(height)
                    .u32(stride)
                    .u32(offset)
                    .u32(scale_bits);
            }
        }
    }

    pub(crate) fn decode(cursor: &mut Cursor<'_>) -> Result<Self, DecodeError> {
        match cursor.u8()? {
            TAG_MAC => Ok(SurfaceHandle::MacOsCaContext {
                context_id: cursor.u32()?,
                width: cursor.u32()?,
                height: cursor.u32()?,
                scale_bits: cursor.u32()?,
            }),
            TAG_WINDOWS => Ok(SurfaceHandle::WindowsDxgiHandle {
                shared_handle: cursor.u64()?,
                adapter_luid: cursor.u64()?,
                width: cursor.u32()?,
                height: cursor.u32()?,
                scale_bits: cursor.u32()?,
            }),
            TAG_LINUX => Ok(SurfaceHandle::LinuxDmaBuf {
                fourcc: cursor.u32()?,
                modifier: cursor.u64()?,
                width: cursor.u32()?,
                height: cursor.u32()?,
                stride: cursor.u32()?,
                offset: cursor.u32()?,
                scale_bits: cursor.u32()?,
            }),
            tag => Err(DecodeError::UnknownTag(tag)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceFrame {
    pub epoch: EngineEpoch,
    pub tab: u64,
    pub frame_seq: u64,
    pub handle: SurfaceHandle,
}

pub const MAX_SURFACE_TABS: usize = 512;

#[derive(Clone, Debug, Default)]
pub struct SurfaceSlot {
    frames: Vec<SurfaceFrame>,
}

impl SurfaceSlot {
    pub fn offer(&mut self, fence: &mut EpochFence, frame: SurfaceFrame) -> bool {
        if !fence.admit(frame.epoch).admitted() {
            return false;
        }
        let current = fence.current();
        self.frames.retain(|held| held.epoch == current);
        let full = self.frames.len() >= MAX_SURFACE_TABS;
        match self.frames.iter_mut().find(|held| held.tab == frame.tab) {
            Some(held) if held.frame_seq >= frame.frame_seq => false,
            Some(held) => {
                *held = frame;
                true
            }
            None if full => false,
            None => {
                self.frames.push(frame);
                true
            }
        }
    }

    pub fn latest(&self, fence: &EpochFence, tab: u64) -> Option<SurfaceFrame> {
        self.frames
            .iter()
            .find(|held| held.tab == tab && held.epoch == fence.current())
            .copied()
    }

    pub fn forget(&mut self, tab: u64) {
        self.frames.retain(|held| held.tab != tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(epoch: u64, frame_seq: u64) -> SurfaceFrame {
        SurfaceFrame {
            epoch: EngineEpoch(epoch),
            tab: 1,
            frame_seq,
            handle: SurfaceHandle::MacOsCaContext {
                context_id: 7,
                width: 800,
                height: 600,
                scale_bits: 2.0f32.to_bits(),
            },
        }
    }

    #[test]
    fn a_surface_from_a_dead_engine_never_replaces_or_outlives_the_new_one() {
        let mut fence = EpochFence::default();
        let mut slot = SurfaceSlot::default();
        assert!(slot.offer(&mut fence, frame(1, 5)));
        assert!(!slot.offer(&mut fence, frame(1, 4)));
        fence.observe(EngineEpoch(2));
        assert_eq!(slot.latest(&fence, 1), None);
        assert!(!slot.offer(&mut fence, frame(1, 9)));
        assert!(slot.offer(&mut fence, frame(2, 1)));
        assert_eq!(slot.latest(&fence, 1), Some(frame(2, 1)));
    }

    #[test]
    fn each_tab_keeps_its_own_latest_surface() {
        let mut fence = EpochFence::default();
        let mut slot = SurfaceSlot::default();
        let on_tab = |tab: u64, frame_seq: u64| SurfaceFrame {
            tab,
            ..frame(1, frame_seq)
        };
        assert!(slot.offer(&mut fence, on_tab(1, 1)));
        assert!(slot.offer(&mut fence, on_tab(2, 1)));
        assert!(slot.offer(&mut fence, on_tab(1, 2)));
        assert_eq!(slot.latest(&fence, 1), Some(on_tab(1, 2)));
        assert_eq!(slot.latest(&fence, 2), Some(on_tab(2, 1)));
        assert_eq!(slot.latest(&fence, 3), None);
        slot.forget(1);
        assert_eq!(slot.latest(&fence, 1), None);
        assert_eq!(slot.latest(&fence, 2), Some(on_tab(2, 1)));
    }

    #[test]
    fn an_engine_cannot_grow_the_surface_table_past_its_cap() {
        let mut fence = EpochFence::default();
        let mut slot = SurfaceSlot::default();
        for tab in 0..MAX_SURFACE_TABS as u64 {
            assert!(slot.offer(&mut fence, SurfaceFrame { tab, ..frame(1, 1) }));
        }
        assert!(!slot.offer(
            &mut fence,
            SurfaceFrame {
                tab: u64::MAX,
                ..frame(1, 1)
            }
        ));
        assert!(slot.offer(
            &mut fence,
            SurfaceFrame {
                tab: 0,
                ..frame(1, 2)
            }
        ));
    }

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Offer {
            epoch: u64,
            tab: u64,
            frame_seq: u64,
        },
        Observe {
            epoch: u64,
        },
        Forget {
            tab: u64,
        },
    }

    fn every_step() -> Vec<Step> {
        let mut steps = Vec::new();
        for epoch in 0..3 {
            for tab in 0..2 {
                for frame_seq in 0..3 {
                    steps.push(Step::Offer {
                        epoch,
                        tab,
                        frame_seq,
                    });
                }
            }
            steps.push(Step::Observe { epoch });
        }
        steps.extend((0..2).map(|tab| Step::Forget { tab }));
        steps
    }

    fn walk(
        slot: &mut SurfaceSlot,
        fence: &mut EpochFence,
        model: &mut [Option<SurfaceFrame>; 2],
        step: Step,
    ) {
        match step {
            Step::Offer {
                epoch,
                tab,
                frame_seq,
            } => {
                let offered = SurfaceFrame {
                    epoch: EngineEpoch(epoch),
                    tab,
                    frame_seq,
                    ..frame(0, 0)
                };
                let before = fence.current();
                let fresh = offered.epoch != EngineEpoch::NONE && offered.epoch >= before;
                let current = before.max(offered.epoch);
                let held = model[tab as usize].filter(|held| fresh && held.epoch == current);
                let expected = fresh && held.is_none_or(|held| held.frame_seq < frame_seq);
                assert_eq!(
                    slot.offer(fence, offered),
                    expected,
                    "{step:?} after {model:?}"
                );
                if fresh {
                    for other in model.iter_mut() {
                        *other = other.filter(|held| held.epoch == current);
                    }
                }
                if expected {
                    model[tab as usize] = Some(offered);
                }
            }
            Step::Observe { epoch } => {
                fence.observe(EngineEpoch(epoch));
            }
            Step::Forget { tab } => {
                slot.forget(tab);
                model[tab as usize] = None;
            }
        }
        for (tab, expected) in model.iter().enumerate() {
            let expected = expected.filter(|held| held.epoch == fence.current());
            assert_eq!(
                slot.latest(fence, tab as u64),
                expected,
                "tab {tab} after {step:?}"
            );
        }
    }

    #[test]
    fn every_three_step_sequence_keeps_each_tab_on_its_own_newest_current_frame() {
        let steps = every_step();
        let mut walked = 0usize;
        for &first in &steps {
            for &second in &steps {
                for &third in &steps {
                    let mut slot = SurfaceSlot::default();
                    let mut fence = EpochFence::default();
                    let mut model = [None; 2];
                    for step in [first, second, third] {
                        walk(&mut slot, &mut fence, &mut model, step);
                    }
                    walked += 1;
                }
            }
        }
        assert_eq!(walked, steps.len().pow(3));
    }

    #[test]
    fn every_handle_round_trips() {
        let handles = [
            SurfaceHandle::MacOsCaContext {
                context_id: 1,
                width: 2,
                height: 3,
                scale_bits: 4,
            },
            SurfaceHandle::WindowsDxgiHandle {
                shared_handle: u64::MAX,
                adapter_luid: 9,
                width: 2,
                height: 3,
                scale_bits: 4,
            },
            SurfaceHandle::LinuxDmaBuf {
                fourcc: 0x3432_5241,
                modifier: 7,
                width: 2,
                height: 3,
                stride: 8,
                offset: 0,
                scale_bits: 4,
            },
        ];
        for handle in handles {
            let mut out = Out::new();
            handle.encode(&mut out);
            let mut cursor = Cursor::new(&out.bytes);
            assert_eq!(SurfaceHandle::decode(&mut cursor), Ok(handle));
            assert_eq!(cursor.finish(), Ok(()));
        }
    }
}
