use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anstream::ColorChoice;
use env_logger::{Target, WriteStyle};
use log::{Log, Metadata, Record};

pub const LOG_ENV: &str = "ARDIA_LOG";
pub const DEFAULT_FILTER: &str = "info,gpui=warn,naga=warn,wgpu=warn,zbus=warn";
const QUEUED_RECORDS: usize = 1024;
const EXIT_FLUSH_LIMIT: Duration = Duration::from_millis(250);

pub fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let filter = std::env::var(LOG_ENV)
            .or_else(|_| std::env::var("RUST_LOG"))
            .unwrap_or_else(|_| DEFAULT_FILTER.to_owned());
        let mut builder = env_logger::Builder::new();
        builder.parse_filters(&filter).format_timestamp_millis();
        let Ok((writer, _)) = QueuedWriter::spawn(io::stderr(), QUEUED_RECORDS) else {
            let _ = builder.try_init();
            return;
        };
        let write_style = write_style(anstream::AutoStream::choice(&io::stderr()));
        let backlog = Arc::clone(&writer.backlog);
        let inner = builder
            .write_style(write_style)
            .target(Target::Pipe(Box::new(writer)))
            .build();
        let max_level = inner.filter();
        if log::set_boxed_logger(Box::new(QueuedLogger { inner, backlog })).is_ok() {
            log::set_max_level(max_level);
        }
    });
}

fn write_style(choice: ColorChoice) -> WriteStyle {
    match choice {
        ColorChoice::Always | ColorChoice::AlwaysAnsi => WriteStyle::Always,
        ColorChoice::Auto | ColorChoice::Never => WriteStyle::Never,
    }
}

pub fn flush() {
    log::logger().flush();
}

struct QueuedLogger {
    inner: env_logger::Logger,
    backlog: Arc<Backlog>,
}

impl Log for QueuedLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        self.inner.enabled(metadata)
    }

    fn log(&self, record: &Record<'_>) {
        self.inner.log(record);
    }

    fn flush(&self) {
        self.backlog
            .wait_until_written(Instant::now() + EXIT_FLUSH_LIMIT);
    }
}

#[derive(Default)]
struct Backlog {
    queued: Mutex<usize>,
    written: Condvar,
}

impl Backlog {
    fn add(&self) {
        if let Ok(mut queued) = self.queued.lock() {
            *queued += 1;
        }
    }

    fn remove(&self) {
        if let Ok(mut queued) = self.queued.lock() {
            *queued = queued.saturating_sub(1);
            if *queued == 0 {
                self.written.notify_all();
            }
        }
    }

    fn wait_until_written(&self, deadline: Instant) -> bool {
        let Ok(mut queued) = self.queued.lock() else {
            return false;
        };
        while *queued > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            match self.written.wait_timeout(queued, left) {
                Ok((guard, _)) => queued = guard,
                Err(_) => return false,
            }
        }
        true
    }
}

struct QueuedWriter {
    records: SyncSender<Vec<u8>>,
    pending: Vec<u8>,
    dropped: Arc<AtomicU64>,
    backlog: Arc<Backlog>,
}

impl QueuedWriter {
    fn spawn(
        sink: impl Write + Send + 'static,
        capacity: usize,
    ) -> io::Result<(Self, JoinHandle<()>)> {
        let (records, queue) = sync_channel(capacity);
        let dropped = Arc::new(AtomicU64::new(0));
        let backlog = Arc::new(Backlog::default());
        let drained = Arc::clone(&dropped);
        let written = Arc::clone(&backlog);
        let handle = std::thread::Builder::new()
            .name("ardia-log-writer".into())
            .spawn(move || drain(queue, sink, &drained, &written))?;
        let writer = Self {
            records,
            pending: Vec::new(),
            dropped,
            backlog,
        };
        Ok((writer, handle))
    }
}

impl Write for QueuedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let record = std::mem::take(&mut self.pending);
        if let Err(TrySendError::Full(_)) = self.enqueue(record) {
            self.record_drop();
        }
        Ok(())
    }
}

impl QueuedWriter {
    fn enqueue(&self, record: Vec<u8>) -> Result<(), TrySendError<Vec<u8>>> {
        self.backlog.add();
        let sent = self.records.try_send(record);
        if sent.is_err() {
            self.backlog.remove();
        }
        sent
    }

    fn record_drop(&self) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
        let _ = self.enqueue(Vec::new());
    }
}

fn drain(queue: Receiver<Vec<u8>>, mut sink: impl Write, dropped: &AtomicU64, backlog: &Backlog) {
    for record in queue {
        let missed = dropped.swap(0, Ordering::Relaxed);
        if missed > 0 {
            let _ = writeln!(
                sink,
                "ardia: dropped {missed} log records while stderr was not being read"
            );
        }
        if !record.is_empty() {
            let _ = sink.write_all(&record);
        }
        let _ = sink.flush();
        backlog.remove();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Level;
    use std::sync::mpsc::{Sender, channel};

    fn enabled(target: &str, level: Level) -> bool {
        let logger = env_logger::Builder::new()
            .parse_filters(DEFAULT_FILTER)
            .build();
        logger.enabled(&Metadata::builder().target(target).level(level).build())
    }

    #[test]
    fn default_filter_keeps_dbus_dispatch_spans_out_of_stderr() {
        assert!(!enabled("zbus::object_server", Level::Info));
        assert!(!enabled("zbus::connection", Level::Info));
        assert!(!enabled("zbus::proxy", Level::Info));
        assert!(enabled("zbus::object_server", Level::Warn));
        assert!(enabled("ardia_app::boot", Level::Info));
        for quiet in ["gpui", "naga", "wgpu"] {
            assert!(!enabled(quiet, Level::Info), "{quiet}");
        }
    }

    struct StalledReader {
        entered: Sender<()>,
        release: Option<Receiver<()>>,
        written: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for StalledReader {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if let Some(release) = self.release.take() {
                let _ = self.entered.send(());
                let _ = release.recv();
            }
            self.written.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn log_record(writer: &mut QueuedWriter, text: &str) {
        writer.write_all(text.as_bytes()).unwrap();
        writer.flush().unwrap();
    }

    #[test]
    fn stalled_stderr_drops_records_instead_of_blocking_the_logger() {
        let (entered_tx, entered) = channel();
        let (release, release_rx) = channel();
        let written = Arc::new(Mutex::new(Vec::new()));
        let reader = StalledReader {
            entered: entered_tx,
            release: Some(release_rx),
            written: Arc::clone(&written),
        };
        let (mut writer, handle) = QueuedWriter::spawn(reader, 2).unwrap();

        log_record(&mut writer, "r1\n");
        entered.recv().unwrap();
        for n in 2..=10 {
            log_record(&mut writer, &format!("r{n}\n"));
        }
        assert_eq!(writer.dropped.load(Ordering::Relaxed), 7);
        assert!(!writer.backlog.wait_until_written(Instant::now()));

        release.send(()).unwrap();
        assert!(
            writer
                .backlog
                .wait_until_written(Instant::now() + Duration::from_secs(60))
        );
        drop(writer);
        handle.join().unwrap();
        assert_eq!(
            String::from_utf8(written.lock().unwrap().clone()).unwrap(),
            "r1\nardia: dropped 7 log records while stderr was not being read\nr2\nr3\n"
        );
    }

    #[test]
    fn a_drop_counted_after_the_writer_went_idle_is_still_reported_before_flush_returns() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let (entered, _) = channel();
        let reader = StalledReader {
            entered,
            release: None,
            written: Arc::clone(&written),
        };
        let (mut writer, handle) = QueuedWriter::spawn(reader, 4).unwrap();
        log_record(&mut writer, "r1\n");
        assert!(
            writer
                .backlog
                .wait_until_written(Instant::now() + Duration::from_secs(60))
        );
        writer.record_drop();
        assert!(
            writer
                .backlog
                .wait_until_written(Instant::now() + Duration::from_secs(60))
        );
        assert_eq!(
            String::from_utf8(written.lock().unwrap().clone()).unwrap(),
            "r1\nardia: dropped 1 log records while stderr was not being read\n"
        );
        drop(writer);
        handle.join().unwrap();
    }

    #[test]
    fn colors_follow_anstreams_choice_for_stderr() {
        assert_eq!(write_style(ColorChoice::Always), WriteStyle::Always);
        assert_eq!(write_style(ColorChoice::AlwaysAnsi), WriteStyle::Always);
        assert_eq!(write_style(ColorChoice::Never), WriteStyle::Never);
        assert_eq!(write_style(ColorChoice::Auto), WriteStyle::Never);
    }

    #[test]
    fn records_reach_stderr_whole_and_in_order() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let (entered, _) = channel();
        let reader = StalledReader {
            entered,
            release: None,
            written: Arc::clone(&written),
        };
        let (mut writer, handle) = QueuedWriter::spawn(reader, 4).unwrap();
        writer.write_all(b"first ").unwrap();
        writer.write_all(b"record\n").unwrap();
        writer.flush().unwrap();
        writer.flush().unwrap();
        log_record(&mut writer, "second record\n");
        drop(writer);
        handle.join().unwrap();
        assert_eq!(
            String::from_utf8(written.lock().unwrap().clone()).unwrap(),
            "first record\nsecond record\n"
        );
    }
}
