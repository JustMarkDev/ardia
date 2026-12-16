import gzip
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
from support import ROOT, REPO, SOURCE, LINUX, DESKTOP_SOURCE, DESKTOP


class ReportCoreTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        compiler = shutil.which(os.environ.get('CXX', 'c++'))
        if compiler is None:
            raise unittest.SkipTest('C++ compiler is unavailable')
        cls.directory = tempfile.TemporaryDirectory(prefix='ardia-report-')
        root = Path(cls.directory.name)
        shim = root / 'include/third_party/zlib'
        shim.mkdir(parents=True)
        (shim / 'zlib.h').write_text('#include <zlib.h>\n')
        cls.binary = root / 'report-core'
        compiled = subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-g',
                                   '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                                   '-I', str(root / 'include'), '-I', str(SOURCE), '-I', str(DESKTOP_SOURCE),
                                   str(ROOT / 'tests/report_core_test.cc'), str(DESKTOP / 'ac_desktop_report_core.cc'),
                                   '-lz', '-o', str(cls.binary)], capture_output=True, text=True, timeout=300)
        if compiled.returncode != 0:
            if 'zlib.h' in compiled.stderr or 'cannot find -lz' in compiled.stderr:
                raise unittest.SkipTest('zlib development files are unavailable')
            raise AssertionError(compiled.stderr)

    @classmethod
    def tearDownClass(cls):
        cls.directory.cleanup()

    def run_binary(self, *args):
        result = subprocess.run([str(self.binary), *[str(arg) for arg in args]], capture_output=True, text=True, timeout=120,
                                env={**os.environ, 'UBSAN_OPTIONS': 'halt_on_error=1'})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stdout

    def test_paths_urls_headers_caps_and_replies(self):
        self.assertEqual(self.run_binary(), 'ok\n')

    def test_gzip_writes_a_stream_gunzip_reads_back_for_empty_small_and_multi_chunk_input(self):
        scratch = Path(self.directory.name)
        samples = {'empty': b'', 'small': 'héllo, report\n'.encode(), 'chunks': os.urandom(200_000) + b'a' * 300_000}
        for name, data in samples.items():
            with self.subTest(name=name):
                source = scratch / f'{name}.bin'
                destination = scratch / f'{name}.gz'
                source.write_bytes(data)
                written = int(self.run_binary('gzip', source, destination))
                self.assertEqual(written, destination.stat().st_size)
                self.assertEqual(gzip.decompress(destination.read_bytes()), data)

    def test_the_caps_names_ids_and_json_limit_are_the_feedback_services(self):
        core = (DESKTOP / 'ac_desktop_report_core.cc').read_text()
        header = (DESKTOP / 'ac_desktop_report_core.h').read_text()
        validate = (REPO / 'infra/feedback/lib/validate.mjs').read_text()
        self.assertIn('export const MAX_JSON_BYTES = 128 * 1024;', validate)
        self.assertIn('kJsonMaxBytes = 128 * 1024;', header)
        for name, cap in (('recording.mp4', 100), ('trace.json.gz', 50), ('local-events.jsonl.gz', 10)):
            self.assertIn(f'if (name === "{name}") return {{', validate)
            self.assertRegex(validate, re.escape(f'if (name === "{name}")') + r'[^\n]*cap: ' + str(cap) + r' \* MIB')
            self.assertIn(f'if (name == "{name}") return {cap} * kMiB;', core)
        self.assertIn(r'/^crash-[1-9][0-9]?\.ips$/', validate)
        self.assertIn(r'/^attachment-[1-9][0-9]?\.[a-z0-9]{1,8}$/', validate)
        self.assertIn('export const ID_PATTERN = /^FB-[2-9A-HJ-NP-Z]{4,5}$/;', (REPO / 'infra/feedback/lib/ids.mjs').read_text())
        state = (REPO / 'crates/ardia-ui/src/report/state.rs').read_text()
        self.assertIn('pub const FEEDBACK_URL: &str = "https://ardia.dev/api/feedback";', state)
        self.assertIn('kEndpoint[] = "https://ardia.dev/api/feedback";', header)
        self.assertIn('pub const INGEST_KEY_HEADER: &str = "X-Ardia-Key";', state)
        self.assertIn('export const INGEST_KEY_HEADER = "X-Ardia-Key";', (REPO / 'packages/core/src/ingestKeys.ts').read_text())

    def test_the_uploader_keeps_the_reply_shape_and_limits(self):
        header = (DESKTOP / 'ac_desktop_report_core.h').read_text()
        self.assertIn('kUploadReplyMaxBytes = 4096;', header)
        self.assertIn('kUploadTimeoutSeconds = 15 * 60;', header)
        self.assertIn('deflateInit2(&stream, 6, Z_DEFLATED, 31, 8, Z_DEFAULT_STRATEGY)', (DESKTOP / 'ac_desktop_report_core.cc').read_text())
        self.assertIn('kDraftsFolder[] = "Report Drafts";', header)


class ReportHostTests(unittest.TestCase):
    def setUp(self):
        self.service = (LINUX / 'ac_linux_report.cc').read_text()
        self.host = (LINUX / 'ac_linux_host.cc').read_text()

    def body(self, start, end):
        return self.service[self.service.index(start):self.service.index(end)]

    def test_every_path_is_checked_as_given_and_again_once_symlinks_are_resolved(self):
        existing = self.body('std::optional<base::FilePath> ExistingDraftPath(', 'std::optional<base::FilePath> NewDraftPath(')
        self.assertLess(existing.index('if (!Inside(drafts, path)) return std::nullopt;'),
                        existing.index('RealPath(paths::FromText<base::FilePath>(path), false)'))
        self.assertIn('!Inside(*real_drafts, paths::Text(*real))', existing)
        fresh = self.body('std::optional<base::FilePath> NewDraftPath(', 'std::optional<std::string> CreateDraft(')
        self.assertLess(fresh.index('if (!Inside(drafts, path)) return std::nullopt;'),
                        fresh.index('RealPath(given.DirName(), false)'))
        self.assertIn('if (!Inside(*real_drafts, paths::Text(real)) || ExistingReparsePoint(real)) return std::nullopt;', fresh)
        remove = self.body('bool RemovePath(', 'double GzipInto(')
        self.assertLess(remove.index('if (!Inside(drafts, path)) return false;'),
                        remove.index('RealPath(given.DirName(), false)'))
        self.assertLess(remove.index('if (!Inside(*real_drafts, paths::Text(real))) return false;'),
                        remove.index('return base::DeletePathRecursively(real);'))
        self.assertIn('ExistingDraftPath(DraftsFolder(documents), path)', self.body('double FileSize(', 'bool RemovePath('))
        gzip_file = self.body('double GzipFile(', 'double GzipText(')
        self.assertIn('ExistingDraftPath(drafts, source)', gzip_file)
        self.assertIn('NewDraftPath(drafts, destination)', gzip_file)
        gzip_text = self.body('double GzipText(', 'struct UploadFile {')
        self.assertIn('const base::FilePath drafts = DraftsFolder(documents);', gzip_text)
        self.assertIn('NewDraftPath(drafts, destination)', gzip_text)
        upload = self.body('UploadFile FindUploadFile(', 'scoped_refptr<network::SharedURLLoaderFactory> SystemLoaderFactory()')
        self.assertIn('ExistingDraftPath(drafts, path)', upload)
        self.assertIn('base::win::ScopedHandle held = OpenDraftHandle(drafts, *real, GENERIC_READ, FILE_SHARE_READ);', upload)
        self.assertIn('if (file.bytes < 1 || file.bytes > max_bytes) return file;', upload)
        self.assertIn('if (cancelled && cancelled->load(std::memory_order_relaxed)) return {};', upload)
        self.assertIn('verified.ReadAndCheck(static_cast<int64_t>(offset), output.subspan(offset, chunk))', upload)
        self.assertIn('loader_->AttachStringForUpload(std::move(*body), type);', self.service)
        self.assertIn('transfer->Put(factory.get(), url, headers, file.path, std::move(file.body));', self.service)
        self.assertIn('base::BindOnce(&FindUploadFile, documents, args[4].GetString(), request.max_bytes, transfer->CancelFlag())', self.service)
        self.assertIn('base::FilePath real = base::MakeAbsoluteFilePath(path);', self.service)
        self.assertIn('report::InsideDrafts(paths::Text(drafts), path, kSeparator)', self.body('bool Inside(', 'void OwnerOnly('))
        self.assertIn('static_cast<char>(base::FilePath::kSeparators[0])', self.service)
        windows = self.body('#if BUILDFLAG(IS_WIN)\nconstexpr DWORD kShareAll', 'std::optional<base::FilePath> RealPath(')
        self.assertIn('FILE_FLAG_OPEN_REPARSE_POINT', windows)
        self.assertIn('GetFinalPathNameByHandleW', windows)
        self.assertIn('report::DosFinalPath(', windows)
        self.assertIn('FILE_ATTRIBUTE_REPARSE_POINT', windows)
        self.assertIn('bool ExistingReparsePoint(const base::FilePath& path) {\n  return base::IsLink(path);', windows)
        output = self.body('base::File OpenDraftOutput(', 'bool SameFileAs(')
        self.assertIn('CREATE_NEW', output)
        self.assertIn('HandleInside(drafts, created.get())', output)
        self.assertIn('return base::File(destination, base::File::FLAG_CREATE_ALWAYS | base::File::FLAG_WRITE);', output)
        gzip_file = self.body('double GzipFile(', 'double GzipText(')
        self.assertIn('base::File input = OpenDraftInput(drafts, *from);', gzip_file)
        self.assertIn('!input.IsValid() || SameFileAs(input, *to)', gzip_file)
        self.assertIn('RemoveDraftFile(input, *from);', gzip_file)
        self.assertIn('RemoveDraftFile(output, destination);', self.body('double GzipInto(', 'double GzipFile('))
        removal = self.body('void RemoveDraftFile(', 'double GzipInto(')
        self.assertIn('DeleteThroughHandle(file.GetPlatformFile());', removal)
        self.assertIn('OpenDraftHandle(drafts, source, GENERIC_READ | DELETE, FILE_SHARE_READ)', self.body('base::File OpenDraftInput(', 'void RemoveDraftFile('))
        tree = self.body('bool RemoveTree(', '#else\nbool ExistingReparsePoint(')
        self.assertIn('kShareReadWrite', tree)
        self.assertIn('if (ReparsePoint(handle.get())) return depth > 0 && DeleteThroughHandle(handle.get());', tree)
        self.assertIn('return RemoveTree(drafts, real, 0);', self.body('bool RemovePath(', 'base::File OpenDraftOutput('))
        self.assertIn('DeleteThroughHandle(existing.get())', output)
        same = self.body('bool SameFileAs(', 'base::File OpenDraftInput(')
        self.assertIn('nFileIndexHigh', same)
        self.assertIn('source.st_dev == target.st_dev && source.st_ino == target.st_ino', same)
        for banned in ('GetTempDir', 'CreateTemporaryFile', 'PathService', 'NormalizeFilePath'):
            self.assertNotIn(banned, self.service)

    def test_a_draft_is_a_private_uuid_folder_under_the_profiles_documents(self):
        draft = self.body('std::optional<std::string> CreateDraft(', 'double FileSize(')
        self.assertIn('documents.AppendASCII(report::kDraftsFolder)', self.service)
        self.assertIn('drafts.AppendASCII(base::Uuid::GenerateRandomV4().AsLowercaseString())', draft)
        self.assertEqual(draft.count('OwnerOnly('), 2)
        owner = self.body('void OwnerOnly(', 'std::optional<base::FilePath> RealPath(')
        self.assertIn('#if BUILDFLAG(IS_POSIX)\n  base::SetPosixFilePermissions(folder, 0700);\n#endif', owner)

    def test_a_json_post_reaches_only_create_and_complete_with_allowed_headers_and_a_bounded_body(self):
        post = self.body('void StartPost(', 'void StartUpload(')
        classify = post.index('report::ClassifyUrl(report::kEndpoint, args[0].GetString())')
        target = post.index('request.target != report::Target::kCreate && request.target != report::Target::kComplete')
        headers = post.index('report::AllowedHeaders(request.target, *given)')
        size = post.index('args[1].GetString().size() > report::kJsonMaxBytes')
        background = post.index('if (BackgroundInstance())')
        send = post.index('transfer->Post(')
        self.assertTrue(classify < target < headers < size < background < send)
        self.assertNotIn('GURL', post)

    def test_a_file_upload_reaches_only_a_report_file_url_with_put_and_a_file_inside_the_draft(self):
        upload = self.body('void StartUpload(', 'void ReplyWithBytes(')
        target = upload.index('request.target != report::Target::kFile || !report::MethodAllowed(request.target, args[2].GetString())')
        headers = upload.index('report::AllowedHeaders(request.target, *given)')
        background = upload.index('if (BackgroundInstance())')
        admit = upload.index('Transfer* transfer = Admit(caller, args[0].GetString(), report::kUploadReplyMaxBytes, std::move(emit), &done);')
        find = upload.index('base::BindOnce(&FindUploadFile, documents, args[4].GetString(), request.max_bytes, transfer->CancelFlag())')
        alive = upload.index('if (!transfer) return;', find)
        size = upload.index('if (!report::UploadSizeAllowed(request, file.bytes)) {')
        send = upload.index('transfer->Put(factory.get(), url, headers, file.path, std::move(file.body));')
        self.assertTrue(target < headers < background < admit < find < alive < size < send)

    def test_requests_carry_no_credentials_follow_no_redirect_and_answer_the_macs_shape(self):
        create = self.body('  void Create(', '  void Start(')
        for line in ('request->credentials_mode = network::mojom::CredentialsMode::kOmit;',
                     'request->redirect_mode = network::mojom::RedirectMode::kError;',
                     'request->load_flags = net::LOAD_DISABLE_CACHE;',
                     'loader_->SetAllowHttpErrorResults(true);', 'loader_->SetAllowPartialResults(true);'):
            self.assertIn(line, create)
        self.assertIn('request->url = GURL(url);', create)
        self.assertEqual(self.service.count('GURL('), 1)
        reply = self.body('base::Value Reply(', 'void Refuse(')
        for field in ('.Set("status", status)', '.Set("body", std::move(body))', '.Set("error", error ? base::Value(std::move(*error)) : base::Value())'):
            self.assertIn(field, reply)
        loaded = self.body('  void OnLoaded(', '  const int caller_;')
        self.assertIn('report::ReplyText(body ? *body : std::string(), reply_limit_)', loaded)
        self.assertIn('Reply(0, std::string(), net::ErrorToString(error))', loaded)
        progress = self.body('  void OnProgress(', '  void OnLoaded(')
        self.assertIn('.Set("type", "upload").Set("id", id_)', progress)
        self.assertIn('if (done_) std::move(done_).Run(true, Reply(0, std::string(), "cancelled"));', self.service)
        state = (REPO / 'crates/ardia-ui/src/report/state.rs').read_text()
        for field in ('Uploading {', 'sent: u64,', 'total: u64,'):
            self.assertIn(field, state)
        app_report = (REPO / 'crates/ardia-app/src/report.rs').read_text()
        self.assertIn('struct JsonReply {', app_report)
        self.assertIn('status: u16,', app_report)

    def test_the_host_routes_report_calls_with_its_documents_and_cancels_a_closed_windows_transfers(self):
        route = self.host[self.host.index('if (ardiacore::LinuxReportInvokes(method)) {'):]
        route = route[:route.index('if (ardiacore::LinuxNotificationsInvokes(method)) {')]
        self.assertIn('profile() ? DocumentDirectory(profile()) : base::FilePath(), id_,', route)
        self.assertIn('if (host) host->Event("ArdiaReport", ardia::desktop_report::kEvent, std::move(event));', route)
        closing = self.host[self.host.index('ShellHostView::~ShellHostView() {'):]
        self.assertIn('ardiacore::LinuxReportCallerGone(id_);', closing[:closing.index('DropPlayer();')])
        self.assertIn('  if (!is_utility()) {\n    for (const char* capability : ardia::desktop_report::kReportCapabilities) capabilities.Append(capability);\n  }', self.host)
        header = (DESKTOP / 'ac_desktop_report_core.h').read_text()
        self.assertIn('kReportCapabilities[] = {"report.files", "report.send"};', header)
        calls = header[header.index('kReportCalls[] = {'):]
        calls = calls[:calls.index('};')]
        for method in ('draftDirectory', 'fileSize', 'removeFile', 'gzipFile', 'gzipText', 'upload', 'post', 'cancelUploads'):
            self.assertIn(f'"ArdiaReport.{method}"', calls)
            self.assertIn(f'"ArdiaReport.{method}"', self.service)
        for refused in ('startRecording', 'stopRecording', 'cancelRecording', 'isRecording', 'recordingThumbnail'):
            self.assertNotIn(refused, calls)
            self.assertNotIn(refused, self.service)
        self.assertIn('std::ranges::any_of(report::kReportCalls,', self.service)

    def test_the_host_does_not_advertise_the_report_calls(self):
        header = (DESKTOP / 'ac_desktop_report_core.h').read_text()
        advertised = header[header.index('kReportCapabilities[] = {'):header.index('};')]
        self.assertNotIn('ArdiaReport.', advertised)
        build = (LINUX / 'BUILD.gn').read_text() + (DESKTOP / 'BUILD.gn').read_text()
        for name in ('"ac_linux_report.cc"', '"ac_linux_report.h"', '"ac_desktop_report_core.cc"', '"ac_desktop_report_core.h"', '"//third_party/zlib"'):
            self.assertIn(name, build)


if __name__ == '__main__':
    unittest.main()
