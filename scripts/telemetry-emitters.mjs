const captures = (source, pattern) => Array.from(source.matchAll(pattern), (match) => match[1]);
const strings = (source) => captures(source, /"([^"]+)"/g);

function required(source, pattern) {
  const match = source.match(pattern);
  if (!match) throw new Error(`Cannot resolve telemetry emitter ${pattern}`);
  return match[1];
}

function body(source, name) {
  return required(source, new RegExp(`(^([ \\t]*)(?:pub(?:\\(\\w+\\))? )?fn ${name}\\([\\s\\S]*?^\\2\\})`, "m"));
}

function literals(...sources) {
  return sources.flatMap((source) => captures(source, /(?:\.(?:insert|entry)\(\s*|\(\s*)"([\w$]+)"\.(?:into|to_owned|to_string)\(\)\s*,/g));
}

function array(source, name) {
  return strings(required(source, new RegExp(`const ${name}:[^=]+?=\\s*\\[([^\\]]+)\\]`)));
}

function gpui(profile, report) {
  const perf = body(report, "perf_event");
  const names = profile("names");
  const variants = (type) => strings(required(names, new RegExp(`named!\\(${type} \\{([^}]+)`)));
  const cadence = profile("record/cadence");
  const activity = captures(required(profile("record/cadence/activity"), /impl FrameActivity \{([\s\S]*?)\n\}/), /Self::\w+ => "(\w+)"/g);
  const fps = captures(required(cadence, /for \(name, value\) in \[([\s\S]*?)\] \{/), /\(\s*"(\w+)"/g);
  const suffixes = captures(body(report, "put_stats"), /format!\("\{prefix\}([^"]+)"/g);
  const [frame, input] = captures(perf, /let prefix = format!\("([^"]+)"/g);
  const [counts, latency] = perf.split("for kind in InputKind::ALL");
  const metrics = required(counts, /put_stats\(&mut fields, &format!\("([^"]+)", metric.name\(\)/);
  const fields = literals(perf);
  const stats = (prefix) => fields.push(...suffixes.map((suffix) => prefix + suffix));
  const formatKeys = (src) => captures(src, /fields.insert\(\s*format!\("([^"]+)"/g);
  const exclude = required(perf, /if \*span == Span::(\w+) \{/);
  const ignored = required(names, new RegExp(`\\b${exclude} => "([^"]+)"`));
  const separator = required(body(names, "field_name"), /name.replace\('\.', "(\w+)"\)/);
  for (const span of variants("Span")) {
    if (span !== ignored) stats(span.replaceAll(".", separator));
  }
  const bands = array(profile("record/frames"), "LATENCY_BAND_NAMES");
  const stalls = array(profile("record/hangs"), "STALL_NAMES");
  const stall = required(latency, /fields.insert\(format!\("([^"]+\{name\})"\), stalls/);
  for (const name of stalls) fields.push(stall.replace("{name}", name));
  const fpsPrefix = required(perf, /\.write\([^;]*&format!\("([^"]+)"\)/);
  const fpsField = required(cadence, /fields.insert\(format!\("([^"]+)"\), value\)/);
  const activityPrefix = required(cadence, /format!\("([^"]+)", kind.name\(\)\)/);
  for (const slot of variants("FrameSlot")) {
    const prefix = frame.replace("{}", slot);
    for (const key of formatKeys(counts)) fields.push(key.replace("{prefix}", prefix));
    for (const metric of variants("FrameMetric")) stats(metrics.replace("{prefix}", prefix).replace("{}", metric));
    const total = fpsPrefix.replace("{prefix}", prefix);
    for (const part of [total, ...activity.map((a) => activityPrefix.replace("{prefix}", total).replace("{}", a))]) {
      for (const name of fps) fields.push(fpsField.replace("{prefix}", part).replace("{name}", name));
    }
    for (const kind of variants("InputKind")) {
      const base = input.replace("{}", slot).replace("{}", kind);
      for (const key of formatKeys(latency.split("let mut any_stall")[0])) {
        const field = key.replace("{prefix}", base);
        if (field.includes("{name}")) fields.push(...bands.map((band) => field.replace("{name}", band)));
        else fields.push(field);
      }
    }
  }
  return fields;
}

export function emittedKeys(read) {
  const source = (name) => (file) => read(`crates/ardia-${name}/src/${file}.rs`).replace(/\/\/[^\n]*/g, "");
  const profile = source("profile");
  const telemetry = source("telemetry");
  const app = source("app");
  const report = profile("report");
  const events = app("telemetry_events");
  const suggest = app("telemetry_events/suggest");
  const memory = app("telemetry_events/memory");
  const launch = body(app("telemetry_events/launch"), "launch_properties");
  const crash = telemetry("crash");
  const native = telemetry("native_crash");
  const daily = telemetry("daily");
  const phone = read("apps/android/app/src/main/kotlin/com/ardia/android/telemetry/TelemetryRecord.kt");
  const phoneEvent = (type) => {
    const block = required(phone, new RegExp(`data class ${type}\\([^\\n]+: PhoneEvent \\{([\\s\\S]*?)\\n    }`));
    const names = strings(required(block, /override val name: String = ([\s\S]*?)override val props:/));
    const fields = captures(block, /"(\w+)" to FieldValue\./g);
    return Object.fromEntries(names.map((name) => [name, fields]));
  };
  const wire = (src, key) => required(src, new RegExp(`const ${key}: &str = "([^"]+)"`));
  const work = memory.includes("work_fields(") ? body(app("telemetry_events/process_work"), "work_fields") : body(memory, "main_process_work");
  const launchFields = [
    ...literals(launch, body(app("launch_journey"), "launch_mark_properties")),
    ...captures(launch, /\[("[^\]]+")\]/g).flatMap(strings),
  ];
  const phoneLaunch = phoneEvent("PerfLaunch").perf_launch;
  if (!phoneLaunch?.includes("launch_ms")) throw new Error("Missing Android perf_launch.launch_ms");
  for (const key of phoneLaunch) {
    if (!launchFields.includes(key)) throw new Error(`Unexpected Android perf_launch.${key}`);
  }
  for (const entry of [body(telemetry("native_crash/sending"), "send"), body(crash, "capture_exception")]) {
    required(entry, /client.capture\(\s*"(\$exception)"/);
  }
  return {
    context: literals(body(telemetry("context/mod"), "context")),
    phone_context: captures(required(phone, /fun context\(([\s\S]+?)\n    \)/), /"\\?([\w$]+)" to FieldValue\./g),
    [required(events, /capture_for\("(perf_launch)"/)]: launchFields,
    [wire(report, "PERF_EVENT")]: gpui(profile, report),
    [required(memory, /capture_for\("(perf_memory)"/)]: [
      ...literals(body(memory, "memory_fields"), body(memory, "memory_event_props"), work, body(app("telemetry_events/process_cpu"), "process_cpu_fields")),
      ...strings(required(body(memory, "take_hangs"), /for field in \[([^\]]+)\]/)),
    ],
    [wire(report, "OMNIBOX_EVENT")]: [...literals(body(report, "omnibox_event")), ...array(suggest, "SUGGEST_FIELDS"), ...literals(body(suggest, "take_search_suggests"))],
    [wire(report, "FREEZE_EVENT")]: literals(
      body(report, "freeze_event"), body(profile("freeze/mod"), "describe"),
      body(events, "coordinator_context"), body(events, "freeze_context"),
    ),
    ...phoneEvent("AppCrashed"),
    "$exception": [
      ...literals(body(native, "properties"), body(native, "crash_details"), body(crash, "exception_properties"), body(crash, "capture_exception")),
      wire(app("webui_pages"), "CRASH_FIELD"),
    ],
    [wire(daily, "DAILY_EVENT")]: literals(body(daily, "daily_properties")),
  };
}
