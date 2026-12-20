use super::{MAX_FRAMES, RawStack};

const ADDRESS_MASK: u64 = 0x0000_7fff_ffff_ffff;
const FRAME_ALIGN: usize = 16;

pub(in crate::platform::freeze) struct Registers {
    pub pc: u64,
    pub lr: u64,
    pub fp: usize,
}

pub(in crate::platform::freeze) fn walk(
    registers: &Registers,
    stack: std::ops::Range<usize>,
    read: impl Fn(usize) -> Option<[u64; 2]>,
    out: &mut RawStack,
) {
    let pc = registers.pc & ADDRESS_MASK;
    let lr = registers.lr & ADDRESS_MASK;
    for address in [pc, lr] {
        if address != 0 {
            out.push(address);
        }
    }
    let last = stack.end.saturating_sub(FRAME_ALIGN);
    let mut frame = registers.fp;
    while out.len() < MAX_FRAMES {
        if !frame.is_multiple_of(FRAME_ALIGN) || frame < stack.start || frame > last {
            break;
        }
        let Some([next, returns_to]) = read(frame) else {
            break;
        };
        let returns_to = returns_to & ADDRESS_MASK;
        if returns_to == 0 {
            break;
        }
        if !(lr != 0 && out.len() == 2 && returns_to == lr) {
            out.push(returns_to);
        }
        let next = next as usize;
        if next <= frame {
            break;
        }
        frame = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack_of(records: &[(usize, [u64; 2])]) -> impl Fn(usize) -> Option<[u64; 2]> {
        let records = records.to_vec();
        move |at| {
            records
                .iter()
                .find(|(address, _)| *address == at)
                .map(|(_, record)| *record)
        }
    }

    fn walked(registers: &Registers, records: &[(usize, [u64; 2])]) -> Vec<u64> {
        let mut out = RawStack::EMPTY;
        walk(registers, 0x7000..0x8000, stack_of(records), &mut out);
        out.addresses[..out.len].to_vec()
    }

    #[test]
    fn the_walk_reports_pc_and_lr_then_each_frames_return_address() {
        let registers = Registers {
            pc: 0xa1,
            lr: 0xb2,
            fp: 0x7100,
        };
        let records = [
            (0x7100, [0x7200, 0xb2]),
            (0x7200, [0x7300, 0xc3]),
            (0x7300, [0x7400, 0xd4]),
            (0x7400, [0, 0]),
        ];
        assert_eq!(walked(&registers, &records), [0xa1, 0xb2, 0xc3, 0xd4]);
    }

    #[test]
    fn a_leaf_function_before_its_prologue_keeps_the_callers_frame() {
        let registers = Registers {
            pc: 0xa1,
            lr: 0xb2,
            fp: 0x7100,
        };
        let records = [(0x7100, [0x7200, 0xc3]), (0x7200, [0, 0])];
        assert_eq!(walked(&registers, &records), [0xa1, 0xb2, 0xc3]);
    }

    #[test]
    fn without_a_link_register_every_frame_record_counts() {
        let registers = Registers {
            pc: 0xa1,
            lr: 0,
            fp: 0x7100,
        };
        let records = [(0x7100, [0x7200, 0xb2]), (0x7200, [0x7300, 0xc3])];
        assert_eq!(walked(&registers, &records), [0xa1, 0xb2, 0xc3]);
    }

    #[test]
    fn the_walk_stops_at_a_bad_frame_pointer() {
        let live = |fp| Registers {
            pc: 0xa1,
            lr: 0,
            fp,
        };
        let record = [(0x7100, [0x7200, 0xb2]), (0x7200, [0x7300, 0xc3])];
        for fp in [0x7101, 0x6ff0, 0x7ff8, 0x8000, 0] {
            assert_eq!(walked(&live(fp), &record), [0xa1], "{fp:#x}");
        }
        let unreadable = [(0x7100, [0x7200, 0xb2])];
        assert_eq!(walked(&live(0x7100), &unreadable), [0xa1, 0xb2]);
    }

    #[test]
    fn a_frame_pointer_that_does_not_climb_ends_the_walk() {
        let registers = Registers {
            pc: 0xa1,
            lr: 0,
            fp: 0x7100,
        };
        let cycle = [(0x7100, [0x7100, 0xb2])];
        assert_eq!(walked(&registers, &cycle), [0xa1, 0xb2]);
        let down = [(0x7200, [0x7100, 0xb2]), (0x7100, [0x7200, 0xc3])];
        let registers = Registers {
            fp: 0x7200,
            ..registers
        };
        assert_eq!(walked(&registers, &down), [0xa1, 0xb2]);
    }

    #[test]
    fn the_walk_keeps_at_most_max_frames_and_strips_pointer_authentication() {
        let records: Vec<(usize, [u64; 2])> = (0..MAX_FRAMES * 2)
            .map(|index| {
                let at = 0x7100 + index * 0x20;
                (
                    at,
                    [
                        (at + 0x20) as u64,
                        0xffff_8000_0000_0000 | (0x100 + index as u64),
                    ],
                )
            })
            .collect();
        let registers = Registers {
            pc: 0xdead_0000_0000_00a1,
            lr: 0,
            fp: 0x7100,
        };
        let mut out = RawStack::EMPTY;
        walk(&registers, 0x7000..0x9000, stack_of(&records), &mut out);
        assert_eq!(out.len(), MAX_FRAMES);
        assert_eq!(out.addresses[0], 0xa1);
        assert_eq!(out.addresses[1], 0x100);
        assert_eq!(
            out.addresses[MAX_FRAMES - 1],
            0x100 + (MAX_FRAMES as u64 - 2)
        );
    }
}
