import { test } from "node:test";
import assert from "node:assert/strict";
import { memoryStop, shortName } from "./memory-stop.ts";

const STOP = ["partition_alloc::internal::OnNoMemoryInternal(unsigned long)", "partition_alloc::TerminateBecauseOutOfMemory(unsigned long)", "partition_alloc::internal::OnNoMemory(unsigned long)"];
const SCRIPT = [...STOP, "blink::ReportV8OOMError(char const*, v8::OOMDetails const&)", "v8::Utils::ReportOOMFailure(v8::internal::Isolate*, char const*, v8::OOMDetails const&)", "v8::internal::V8::FatalProcessOutOfMemory(v8::internal::Isolate*, char const*, v8::OOMDetails const&)"];
const BLINK = [...STOP, "blink::(anonymous namespace)::PartitionsOutOfMemoryUsing2G(unsigned long)", "blink::Partitions::HandleOutOfMemory(unsigned long)", "partition_alloc::PartitionRoot::OutOfMemory(unsigned long)", "partition_alloc::internal::PartitionBucket::SlowPathAlloc(partition_alloc::PartitionRoot*)", "partition_alloc::PartitionRoot::Alloc(unsigned long)"];

test("crashes that share one stop are told apart by what asked for the memory", () => {
  const cases: [string[], string][] = [
    [[...SCRIPT, "v8::internal::HeapAllocator::AllocateRawSlowPath(int)", "v8::internal::Factory::CodeBuilder::BuildInternal(bool)", "v8::internal::Factory::CodeBuilder::Build()", "v8::internal::regexp::RegExpMacroAssemblerARM64::GetCode(int)", "v8::internal::regexp::Compiler::Assemble(int)"], "v8::internal::regexp::RegExpMacroAssemblerARM64::GetCode"],
    [[...SCRIPT, "v8::internal::Heap::FatalProcessOutOfMemory(char const*)", "v8::internal::Heap::CheckIneffectiveMarkCompact(unsigned long, double)", "v8::internal::Heap::CollectGarbage(int)", "v8::internal::HeapAllocator::AllocateRawSlowPath(int)", "v8::internal::Factory::NewFillerObject(int)"], "v8::internal::Factory::NewFillerObject"],
    [[...SCRIPT, "v8::internal::Heap::FatalProcessOutOfMemory(char const*)", "v8::internal::Scavenger::Process(int)"], "v8::internal::Scavenger::Process"],
    [[...BLINK, "blink::StringImpl::CreateUninitialized(unsigned int)", "blink::WebSocketChannelImpl::GetTextMessage()"], "blink::StringImpl::CreateUninitialized"],
    [[...STOP, "partition_alloc::internal::PartitionExcessiveAllocationSize(unsigned long)", "__alloc_token__Znwm", "std::__Cr::vector<unsigned char, std::__Cr::allocator<unsigned char>>::__insert_with_size(int)", "rx::mtl::RenderCommandEncoder::setBytes(int)"], "rx::mtl::RenderCommandEncoder::setBytes"],
    [["base::internal::OnNoMemoryInternal(unsigned long)", "base::TerminateBecauseOutOfMemory(unsigned long)", "_malloc_zone_realloc", "void media::Decoder::Grow<int>(int)"], "media::Decoder::Grow"],
  ];
  for (const [stack, cause] of cases) assert.equal(memoryStop(stack)?.cause, cause);
});

test("a crash that isn't out of memory is left alone, even when an allocator is on its stack", () => {
  assert.equal(memoryStop([]), null);
  assert.equal(memoryStop([null, null, null]), null);
  assert.equal(memoryStop(["logging::LogMessage::HandleFatal(unsigned long)", ...STOP.map(() => "a::b()")]), null);
  assert.equal(memoryStop(["tabs::Restore(int)", "a::b()", "c::d()", ...STOP]), null);
});

test("an unnamed caller is never replaced by a frame further down", () => {
  assert.deepEqual(memoryStop([...STOP, null, "main"]), { at: 3, cause: "" });
  assert.deepEqual(memoryStop(STOP), { at: 3, cause: "" });
});

test("a hostile frame name costs milliseconds, whatever it repeats", () => {
  const hostile = ["<".repeat(250_000) + ">".repeat(250_000), "<>".repeat(250_000), "_R" + "s".repeat(500_000), "_R" + "7".repeat(500_000), "a ".repeat(250_000), "decltype(" + "(".repeat(500_000), "a::".repeat(170_000)];
  for (const name of hostile) {
    const started = performance.now();
    for (let i = 0; i < 20; i++) shortName(name);
    const took = performance.now() - started;
    assert.ok(took < 1000, `${name.slice(0, 12)}: ${took} ms`);
  }
});

test("operators keep the brackets that aren't templates", () => {
  assert.equal(shortName("a::B<c::D<int>, e>::operator->()"), "a::B::operator->");
  assert.equal(shortName("a::operator<<(std::ostream&, a::B<int> const&)"), "a::operator<<");
});
