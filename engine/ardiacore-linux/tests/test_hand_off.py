import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from support import ROOT, REPO, SOURCE, LINUX, DESKTOP_SOURCE

CORE = SOURCE / 'ardia/core'
PATCHES = ROOT.parent / 'patches'


class HandOffTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix='ardia-hand-off-')
        cls.binary = Path(cls.directory.name) / 'hand-off'
        subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g', '-pthread',
                        '-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE),
                        str(ROOT / 'tests/hand_off_test.cc'), '-o', str(cls.binary)],
                       check=True, text=True, timeout=180)
        subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++20', '-O2', '-D_FORTIFY_SOURCE=2', '-Wall', '-Wextra', '-Werror',
                        '-c', '-o', os.devnull, '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE),
                        str(ROOT / 'tests/hand_off_test.cc')],
                       check=True, text=True, timeout=180)

    @classmethod
    def tearDownClass(cls):
        cls.directory.cleanup()

    def run_case(self, scenario, parent=None):
        with tempfile.TemporaryDirectory(prefix='ah-', dir=parent) as scratch:
            result = subprocess.run([str(self.binary), scenario, scratch], text=True, timeout=60, capture_output=True,
                                    env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stdout, 'ok\n')

    def test_the_first_launch_takes_the_engine_lock_for_life_and_the_app_can_still_claim_its_own_lock(self):
        self.run_case('engine-lock')

    def test_the_engine_lock_works_on_the_file_system_beside_the_tests(self):
        self.run_case('engine-lock', parent=Path(__file__).resolve().parent)

    def test_a_linked_folder_or_fifo_or_second_name_for_the_engine_lock_stops_the_launch(self):
        self.run_case('engine-lock-refused')

    def test_the_earlier_ardia_probe_takes_no_lasting_lock_and_refuses_a_linked_lock_after_releasing(self):
        self.run_case('earlier')

    def test_an_earlier_ardia_gets_the_singleton_released_before_any_wait_and_takes_the_links(self):
        self.run_case('earlier-releases-first')

    def test_an_earlier_ardia_that_quits_while_the_launch_waits_is_reported_not_continued(self):
        self.run_case('earlier-quits')

    def test_a_relaunch_without_links_keeps_the_grace_when_an_exiting_ardia_still_accepts_connections(self):
        self.run_case('grace-without-links')

    def test_every_launch_takes_the_profile_lock_for_life_and_a_linked_fifo_or_second_name_is_refused(self):
        self.run_case('profile-lock')

    def test_a_launch_whose_profile_another_ardia_holds_never_opens_it_and_only_its_own_data_folder_hands_off(self):
        self.run_case('profile-held')

    def test_a_live_ardia_from_before_both_locks_keeps_its_profile_and_is_recorded_or_else_keeps_its_singleton_lock(self):
        self.run_case('legacy-owner')

    def test_a_restart_becomes_the_browser_only_once_both_locks_come_free(self):
        self.run_case('profile-restart')

    def test_open_url_open_urls_and_open_window_requests_are_one_escaped_json_line(self):
        self.run_case('requests')

    def test_a_launch_is_planned_as_links_a_window_of_its_own_or_a_refusal(self):
        self.run_case('plans')

    def test_a_launch_hands_its_links_over_as_one_ordered_batch_and_falls_back_to_one_by_one_for_an_older_ardia(self):
        self.run_case('batch')

    def test_a_launch_with_no_link_a_window_switch_or_a_foreign_link_asks_for_a_window_of_its_own(self):
        self.run_case('window')

    def test_the_links_go_as_one_batch_and_interrupted_polls_are_retried(self):
        self.run_case('deliver')

    def test_a_refused_link_leaves_it_unopened_and_the_rest_still_go(self):
        self.run_case('refused-link')

    def test_a_refused_connection_stops_and_says_why(self):
        self.run_case('closed')

    def test_an_invalid_or_too_deep_answer_after_a_request_is_never_resent(self):
        self.run_case('invalid')

    def test_a_lost_answer_after_a_request_is_never_resent(self):
        self.run_case('hung-up')

    def test_a_saturated_backlog_is_retried_until_the_deadline_and_never_blocks(self):
        self.run_case('saturated')

    def test_a_queued_connection_that_never_answers_ends_at_the_deadline(self):
        self.run_case('never-answers')

    def test_a_reply_in_slow_fragments_that_crosses_the_deadline_fails(self):
        self.run_case('slow-fragments')

    def test_a_reply_in_fragments_within_the_deadline_opens_the_link(self):
        self.run_case('fragments')

    def test_a_socket_that_appears_while_the_app_starts_is_waited_for(self):
        self.run_case('late')

    def test_a_socket_that_never_appears_fails_at_the_deadline(self):
        self.run_case('never-bound')

    def test_an_engine_lock_let_go_after_the_grace_fails_since_the_singleton_is_already_released(self):
        self.run_case('released')

    def test_a_relaunch_while_the_old_ardia_exits_keeps_the_singleton_and_becomes_the_browser(self):
        self.run_case('restart')

    def test_the_singleton_owner_is_one_chromium_would_misjudge_only_when_live_here_named_like_ardia_and_not_our_descendant(self):
        self.run_case('profile-owner')

    def test_a_misjudged_ardia_gets_a_bounded_wait_for_its_socket_and_only_a_launch_without_flock_is_refused_when_it_stays_silent(self):
        self.run_case('profile-guard')

    def test_the_engine_build_zero_initialises_locals_so_chromium_kills_nothing_when_no_singleton_lock_is_left(self):
        args = (REPO / 'engine/patches/build/gn_defines.sh').read_text()
        self.assertIn('  is_official_build=true\n', args)
        self.assertIn('  dcheck_always_on=false\n', args)
        for override in ('init_stack_vars', 'is_asan', 'is_msan', 'is_ubsan', 'use_clang_coverage'):
            self.assertNotIn(override, args)

    def test_a_launch_beside_a_holder_still_starting_waits_for_its_singleton_instead_of_taking_it_first(self):
        self.run_case('starting-holder')
        glue = (LINUX / 'ac_linux_hand_off_launch.cc').read_text()
        claim = glue[glue.index('int ClaimArdiaEngine('):glue.index('int HandOffAfterSingleton(')]
        self.assertLess(claim.index('linux_hand_off::ClaimLocks('), claim.index('linux_hand_off::AwaitStartingHolder('))
        self.assertLess(claim.index('linux_hand_off::AwaitStartingHolder('), claim.index('linux_hand_off::GuardProfile('))
        waited = claim[claim.index('linux_hand_off::AwaitStartingHolder('):claim.index('linux_hand_off::GuardProfile(')]
        self.assertIn('linux_hand_off::LiveSingletonOwner(profile_dir, probe, linux_hand_off::ProfileLockHolder(profile_fd))', waited)
        self.assertIn('linux_hand_off::LockFileAge(profile_fd,', waited)
        self.assertIn('clock_gettime(CLOCK_REALTIME, &now)', waited)
        self.assertNotIn('AgeOf', waited)
        self.assertNotIn('SeenMisjudgedOwner', waited)

    def test_the_guard_waits_only_while_the_owner_is_young_enough_to_be_before_its_listen(self):
        self.run_case('owner-age')
        glue = (LINUX / 'ac_linux_hand_off_launch.cc').read_text()
        self.assertIn('linux_hand_off::GuardProfile(profile_dir, owner, &AgeOf,', glue)
        age = glue[glue.index('std::optional<uint64_t> StartTicksOf(pid_t pid) {'):glue.index('std::optional<pid_t> ParentOf(')]
        self.assertIn('probe.start_ticks_of = &StartTicksOf;', glue)
        for read in ('StatOf(pid)', 'linux_hand_off::StartTicks(', 'StartTicksOf(pid)', 'CLOCK_BOOTTIME', 'sysconf(_SC_CLK_TCK)',
                     'linux_hand_off::MillisecondsSinceStart('):
            self.assertIn(read, age)

    def test_every_path_and_peer_text_in_a_message_stays_one_printable_line(self):
        self.run_case('printable')

    def test_a_lock_file_that_belongs_to_another_user_is_refused(self):
        self.run_case('lock-owner')

    def test_an_engine_lock_free_again_after_the_singleton_becomes_this_launchs_and_still_checks_for_an_earlier_ardia(self):
        self.run_case('free-at-retry')

    def test_links_go_only_to_the_process_the_lock_file_names(self):
        self.run_case('peer')

    def test_a_launch_with_a_switch_no_window_can_honour_even_padded_is_refused_before_anything_is_sent(self):
        self.run_case('switches')

    def test_a_held_engine_lock_leaves_the_launch_to_chromiums_singleton(self):
        self.run_case('held-continues')

    def test_a_launch_with_links_counts_an_ardia_as_live_only_once_it_answers_the_first_link(self):
        self.run_case('grace-needs-a-reply')

    def test_a_launch_without_links_whose_ardia_quit_after_the_grace_says_so_instead_of_claiming_it_runs(self):
        self.run_case('gone-after-grace')

    def test_a_profile_folder_without_flock_leaves_headless_and_webui_launches_unlocked_and_refuses_the_app(self):
        self.run_case('profile-lock-unsupported')

    def test_the_profile_lock_comes_before_the_engine_lock_so_two_cold_launches_never_split_them(self):
        self.run_case('lock-order')

    def test_the_marker_lives_in_a_kept_sentinel_every_message_starts_with(self):
        self.run_case('sentinel')
        core = (LINUX / 'ac_linux_hand_off.cc').read_text()
        self.assertIn('extern const char kHandOffSentinel[] __attribute__((used, retain)) = "Ardia hand-off: ";', core)
        self.assertIn('extern const char kHandOffSentinel[];', (LINUX / 'ac_linux_hand_off.h').read_text())
        self.assertIn('return std::string(kHandOffSentinel, kMarker.size()) + Printable(message);', core)
        self.assertLess(core.index('kHandOffSentinel[]'), core.index('namespace {'))

    def test_lock_and_socket_paths_are_built_in_the_data_folder(self):
        self.run_case('folders')

    def test_launch_arguments_lose_the_data_dir_value_and_only_shell_urls_go(self):
        self.run_case('args')

    def test_the_launch_only_refusal_it_falls_back_on_is_the_one_the_running_ardia_sends(self):
        header = (LINUX / 'ac_linux_hand_off.h').read_text()
        refusal = 'inline constexpr std::string_view kLaunchOnlyRefusal = "This connection can only open links.";'
        self.assertIn(refusal, header)
        app = (REPO / 'crates/ardia-app/src/launch_open.rs').read_text()
        self.assertIn('pub const LAUNCH_ONLY_REFUSAL: &str = "This connection can only open links.";', app)
        self.assertIn('crate::launch_open::LAUNCH_ONLY_REFUSAL', (REPO / 'crates/ardia-app/src/ipc.rs').read_text())

    def test_every_message_the_hand_off_prints_begins_with_the_marker(self):
        core = (LINUX / 'ac_linux_hand_off.cc').read_text()
        self.assertIn('inline constexpr std::string_view kMarker = "Ardia hand-off: ";',
                      (LINUX / 'ac_linux_hand_off.h').read_text())
        self.assertIn('return std::string(kHandOffSentinel, kMarker.size()) + Printable(message);', core)
        self.assertEqual(core.count('outcome.err ='), 1)
        self.assertIn('outcome.err = Line(message);', core)
        self.assertEqual(core.count('outcome.out ='), 4)
        self.assertEqual(core.count('outcome.out = Line(who + '), 4)
        self.assertEqual(core.count('kMarker'), 1)
        glue = (LINUX / 'ac_linux_hand_off_launch.cc').read_text()
        self.assertEqual(glue.count('fprintf('), 2)

    def test_the_hand_off_is_armed_for_the_app_library_and_the_profile_lock_for_every_launch(self):
        switches = (CORE / 'ac_launch_switches_linux.cc').read_text()
        self.assertNotIn('g_ardia_profile_acquired', switches)
        captured = switches.index('const std::vector<std::string> launch_argv =')
        self.assertLess(captured, switches.index('command->AppendSwitch(kBackgroundSwitch);'))
        self.assertLess(captured, switches.index('command->AppendSwitch(switches::kNoStartupWindow);'))
        library = switches[switches.index('if (linux_app::ShouldLoadAppLibrary(launch_env)) {'):]
        library = library[:library.index('if (command->HasSwitch(kBackgroundSwitch)) {')]
        armed = library[library.index('if (data_dir && !data_dir->empty()) {'):]
        self.assertIn('SetLinuxHandOffLaunch(*data_dir, launch_argv);', armed)
        self.assertEqual(switches.count('SetLinuxHandOffLaunch('), 1)
        glue = (LINUX / 'ac_linux_hand_off_launch.cc').read_text()
        claim = glue[glue.index('int ClaimArdiaEngine(const base::FilePath& user_data_dir) {'):glue.index('int HandOffAfterSingleton(')]
        self.assertNotIn('ClaimEngine(', claim)
        self.assertNotIn('ClaimProfile(', claim)
        guard = claim[claim.index('const std::string profile_dir = user_data_dir.value();'):]
        self.assertLess(guard.index('linux_hand_off::ClaimLocks(profile_dir, Launch().data_dir, &lock)'), guard.index('GuardProfile('))
        self.assertNotIn('Report(linux_hand_off::GuardProfile', guard)
        refusal = guard[guard.index('linux_hand_off::GuardProfile('):]
        self.assertIn('return Report(linux_hand_off::RefuseBesideSilentOwner(lock, socket));', refusal)
        self.assertNotIn('return 0;', guard)
        self.assertIn('&lock.profile_owner_seen', guard)
        evidence = guard[guard.index('const linux_hand_off::Owner owner ='):guard.index('linux_hand_off::GuardProfile(')]
        self.assertIn('linux_hand_off::SeenMisjudgedOwner(profile_dir, probe)', evidence)
        self.assertIn('lock.seen_owner = std::move(seen);', evidence)
        self.assertIn('"/stat"', glue)
        self.assertIn('"/cmdline"', glue)
        self.assertIn('linux_hand_off::kCommandLineLimit', glue)
        self.assertIn('probe.command_line_of = &CommandLineOf;', glue)
        self.assertIn('base::ReadSymbolicLink(base::FilePath("/proc/" + process + "/exe"), &executable)', glue)
        self.assertIn('gethostname(host, sizeof(host) - 1)', glue)
        after = glue[glue.index('int HandOffAfterSingleton('):]
        self.assertIn('if (!engine && lock.profile.dir.empty()) {', after)
        self.assertNotIn('return 0;\n  }\n  if (Launch().data_dir.empty()', after)
        self.assertIn('linux_hand_off::HandOffAfterSingleton(CoreLaunch(),', after)
        self.assertIn('release_singleton, owner));', after)
        checked = after[after.index('linux_hand_off::OwnerCheck owner;'):after.index('return Report(')]
        self.assertIn('linux_hand_off::MisjudgedProcess(pid, probe)', checked)
        self.assertIn('linux_hand_off::SeenMisjudgedOwner(dir, probe)', checked)
        self.assertIn('return linux_hand_off::RememberOwner(dir, seen);', checked)
        self.assertIn('owner.forget = [dir = lock.profile.dir] { linux_hand_off::ForgetOwner(dir); };', checked)
        self.assertNotIn('SingletonLock', checked)
        self.assertIn('static base::NoDestructor<linux_hand_off::EngineLock> lock;', glue)
        self.assertIn('return CHROME_RESULT_CODE_NORMAL_EXIT_PROCESS_NOTIFIED;', glue)
        self.assertIn('return CHROME_RESULT_CODE_PROFILE_IN_USE;', glue)
        self.assertIn('case linux_hand_off::Verdict::kContinue:\n      return 0;', glue)
        self.assertIn('url_formatter::FixupRelativeFile(current, path)', glue)
        self.assertIn('linux_hand_off::LaunchArgs(command.GetArgs(), Launch().argv)', glue)
        self.assertNotIn('Cleanup', glue)
        build = (LINUX / 'BUILD.gn').read_text()
        target = build[build.index('source_set("hand_off") {'):]
        target = target[:target.index('}\n') + 2]
        for name in ('ac_linux_hand_off.cc', 'ac_linux_hand_off.h', 'ac_linux_hand_off_launch.cc', 'ac_linux_hand_off_launch.h',
                     '":open_urls_core"', '"//chrome/common:constants"', '"//components/url_formatter"'):
            self.assertIn(name, target)
        self.assertIn('"//ardia/linux:hand_off"', (CORE / 'BUILD.gn').read_text())

    def test_the_core_never_reads_proc_and_hands_off_only_after_the_singleton_and_a_release_point(self):
        core = (LINUX / 'ac_linux_hand_off.cc').read_text()
        self.assertNotIn('/proc', core)
        self.assertIn('O_NOFOLLOW | O_CLOEXEC | O_NOCTTY | O_NONBLOCK', core)
        self.assertIn('SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK', core)
        self.assertNotIn('SO_RCVTIMEO', core)
        self.assertNotIn('"busy"', core)
        claim = core[core.index('Outcome ClaimEngine('):core.index('Outcome HandOffAfterSingleton(')]
        for call in ('Hand(', 'release_singleton', 'Sleep(', 'connect('):
            self.assertNotIn(call, claim)
        self.assertIn('Outcome ClaimProfile(const std::string& profile_dir, ProfileLock* lock, LockNeed need, LockCall call) {',
                      claim)
        locks = claim[claim.index('Outcome ClaimLocks('):]
        self.assertLess(locks.index('ClaimProfile('), locks.index('ClaimEngine('))
        self.assertIn('ClaimEngine(data_dir, lock, !lock->profile.fd.valid() || lock->profile.ours)', locks)
        self.assertIn('data_dir.empty() ? LockNeed::kBestEffort : LockNeed::kRequired', locks)
        after = core[core.index('Outcome HandOffAfterSingleton('):core.index('Outcome HandOffToEarlier(')]
        self.assertEqual(after.count('release_singleton();'), 1)
        wrapper = after[after.index('const std::function<void()> release = [&] {'):after.index('LockState state = settle(')]
        self.assertLess(wrapper.index('if (released_singleton) return;'), wrapper.index('release_singleton();'))
        self.assertLess(wrapper.index('owner.remember(*legacy)'), wrapper.index('release_singleton();'))
        self.assertIn('legacy && (profile.ours || !profile.fd.valid()) && !(owner.remember && owner.remember(*legacy));',
                      wrapper)
        self.assertLess(wrapper.index('release_singleton();'),
                        wrapper.index('if (unrecorded) PutBackSingletonLock(profile.dir, *legacy);'))
        self.assertNotIn('symlink(', after)
        put_back = core[core.index('bool PutBackSingletonLock('):core.index('std::optional<SeenOwner> SeenMisjudgedOwner(')]
        self.assertIn('return symlink(owner.target.c_str(), FolderFile(profile_dir, kSingletonLockName).c_str()) == 0;', put_back)
        self.assertNotIn('unlink(', put_back)
        self.assertNotIn('rename(', put_back)
        remember = core[core.index('bool RememberOwner('):core.index('OwnerSocket GuardProfile(')]
        self.assertIn('FolderFile(profile_dir, kProfileOwnerName)', remember)
        self.assertNotIn('kSingletonLockName', remember)
        self.assertIn('rename(staged.c_str(), link.c_str())', remember)
        forget = core[core.index('void ForgetOwner('):core.index('std::optional<uint64_t> StartTicks(')]
        self.assertIn('unlink(FolderFile(profile_dir, kProfileOwnerName).c_str());', forget)
        self.assertNotIn('kSingletonLockName', forget)
        self.assertIn('} else if (!legacy && profile.ours && owner.forget) {', after)
        self.assertLess(after.index('std::optional<SeenOwner> legacy;'), after.index('LockState state = settle('))
        continuing = after[after.index('if (state == LockState::kOurs) {'):]
        self.assertLess(continuing.index('owner.current()'), continuing.index('HandOffToEarlier('))
        self.assertLess(after.index('if (state == LockState::kOurs) {'), after.index('release();'))
        self.assertLess(after.index('release();'), after.index('Hand('))
        self.assertLess(after.index('AwaitGrace('), after.index('release();'))
        self.assertLess(after.index('profile_owner_seen'), after.index('AwaitGrace('))
        self.assertLess(after.index('HandOffToEarlier('), after.index('release();'))
        self.assertIn('HandOffToEarlier(launch, pacer, release,', after)
        earlier = core[core.index('Outcome HandOffToEarlier('):]
        self.assertLess(earlier.index('release_singleton();'), earlier.index('Hand('))
        self.assertLess(earlier.index('if (state == LockState::kOurs) return Outcome();'), earlier.index('release_singleton();'))
        self.assertLess(earlier.index('AwaitGrace('), earlier.index('release_singleton();'))
        self.assertEqual(earlier.count('release_singleton();'), 1)
        hand = core[core.index('Outcome Hand(const Launch& launch,'):core.index('std::string_view TrimmedAsChromiumReadsIt(')]
        self.assertLess(hand.index('PlanLaunch(launch.argv'), hand.index('ReachSocket('))
        self.assertLess(hand.index('if (plan.kind == Plan::Kind::kRefuse) return refuse_as('), hand.index('ReachSocket('))
        window = hand[hand.index('if (plan.kind == Plan::Kind::kWindow) {'):hand.index('const Takeable& takeable = plan.takeable;')]
        self.assertLess(window.index('plan.bare && Released(recheck)'), window.index('OpenWindowRequest('))
        guard = core[core.index('OwnerSocket GuardProfile('):core.index('Outcome RefuseBesideSilentOwner(')]
        for call in ('release_singleton', 'Failed(', 'Outcome'):
            self.assertNotIn(call, guard)
        self.assertIn('kGraceMilliseconds', guard)
        self.assertIn('const std::string link = FolderFile(profile_dir, kSingletonSocketName);', guard)
        retried = guard[guard.index('for (;;) {'):]
        self.assertIn('Address(SocketBehind(link))', retried)
        self.assertIn('if (left <= 0) return OwnerSocket::kSilent;', retried)
        behind = core[core.index('std::string SocketBehind('):core.index('bool Retryable(')]
        self.assertIn('readlink(link.c_str(), target, sizeof(target) - 1)', behind)
        self.assertNotIn('realpath', behind)
        refusal = core[core.index('Outcome RefuseBesideSilentOwner('):core.index('Outcome ClaimEngine(')]
        self.assertNotIn('release_singleton', refusal)
        self.assertIn('socket != OwnerSocket::kSilent || lock.profile.fd.valid()', refusal)

    def test_chromium_takes_the_engine_lock_before_the_singleton_and_hands_off_only_after_it(self):
        series = (PATCHES / 'series').read_text().splitlines()
        self.assertIn('chromium chromium-profile-acquired-hook.patch mac', series)
        self.assertIn('chromium chromium-linux-launch-config.patch linux', series)
        patch = (PATCHES / 'chromium-linux-launch-config.patch').read_text()
        self.assertIn('+#include "ardia/linux/ac_linux_hand_off_launch.h"  // nogncheck', patch)
        before = ('       base::PathService::CheckedGet(chrome::DIR_USER_DATA);\n \n+#if BUILDFLAG(IS_LINUX)\n'
                  '+  if (const int ardia_exit_code = ardiacore::ClaimArdiaEngine(user_data_dir)) {\n+    return ardia_exit_code;\n'
                  '+  }\n+#endif\n+\n   // On platforms that support the process rendezvous, acquire the process\n')
        self.assertIn(before, patch)
        after = ('     return process_singleton_result;\n   }\n+#if BUILDFLAG(IS_LINUX)\n'
                 '+  if (const int ardia_exit_code = ardiacore::HandOffAfterSingleton(\n'
                 '+          [] { ChromeProcessSingleton::GetInstance()->Cleanup(); })) {\n+    return ardia_exit_code;\n'
                 '+  }\n+#endif\n #endif\n')
        self.assertIn(after, patch)
        self.assertEqual(patch.count('Cleanup()'), 1)
        self.assertNotIn('g_ardia_profile_acquired', patch)


if __name__ == '__main__':
    unittest.main()
