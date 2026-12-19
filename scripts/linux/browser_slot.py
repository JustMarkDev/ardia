#!/usr/bin/env python3
import argparse
import fcntl
import os
import signal
import subprocess
import sys
import time

FORWARDED_SIGNALS = (signal.SIGTERM, signal.SIGINT, signal.SIGHUP)
DESCRIPTION = (
    "Run a command while holding one of N browser slots. Every Ardia a release check starts on a CI runner "
    "renders on llvmpipe and wants whole CPUs, so checks sharing --dir run at most N at a time "
    "(--slots, else ARDIA_BROWSER_SLOTS, else half the CPUs this process may use, at least one)."
)
EPILOG = (
    "A slot is a flock on DIR/slot-<i> that the command inherits, so it stays taken while the command or anything "
    "it started runs, even if this wrapper dies, and frees itself once they are gone. The command's exit status comes back, "
    "and a command killed by a signal exits 128 plus that signal."
)


def slots_for_cpus(cpus):
    return max(1, int(cpus) // 2)


def usable_cpus():
    try:
        return len(os.sched_getaffinity(0))
    except AttributeError:
        return os.cpu_count() or 1


def configured_slots(requested, environ):
    if requested is not None:
        return max(1, requested)
    from_env = environ.get("ARDIA_BROWSER_SLOTS", "").strip()
    if from_env.isdigit() and int(from_env) > 0:
        return int(from_env)
    return slots_for_cpus(usable_cpus())


def acquire(directory, slots, poll_seconds, sleep=time.sleep):
    os.makedirs(directory, exist_ok=True)
    while True:
        for index in range(slots):
            fd = os.open(os.path.join(directory, f"slot-{index}"), os.O_RDWR | os.O_CREAT, 0o600)
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                os.close(fd)
                continue
            return index, fd
        sleep(poll_seconds)


def run_holding_slot(command, slot_fd):
    child = subprocess.Popen(command, close_fds=True, pass_fds=(slot_fd,))

    def forward(signum, _frame):
        if child.poll() is None:
            child.send_signal(signum)

    for signum in FORWARDED_SIGNALS:
        signal.signal(signum, forward)
    code = child.wait()
    return 128 - code if code < 0 else code


def parse_args(argv):
    parser = argparse.ArgumentParser(prog="browser_slot.py", usage="%(prog)s --dir DIR [--slots N] -- COMMAND [ARGS...] | --print-slots [--cpus N]", description=DESCRIPTION, epilog=EPILOG)
    parser.add_argument("--dir")
    parser.add_argument("--slots", type=int)
    parser.add_argument("--poll", type=float, default=0.25)
    parser.add_argument("--print-slots", action="store_true")
    parser.add_argument("--cpus", type=int)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    if args.command and args.command[0] == "--":
        args.command = args.command[1:]
    return parser, args


def main(argv=None):
    parser, args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.print_slots:
        print(slots_for_cpus(args.cpus) if args.cpus is not None else configured_slots(args.slots, os.environ))
        return 0
    if not args.dir or not args.command:
        parser.error("needs --dir and a command after --")
    slots = configured_slots(args.slots, os.environ)
    started = time.monotonic()
    index, fd = acquire(args.dir, slots, args.poll)
    try:
        print(f"browser slot {index + 1}/{slots} after {time.monotonic() - started:.1f} s", file=sys.stderr, flush=True)
        return run_holding_slot(args.command, fd)
    finally:
        os.close(fd)


if __name__ == "__main__":
    sys.exit(main())
