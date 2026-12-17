use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui::STEPPED_ANIMATION_CLOCK as STEPPED;

thread_local! {
    static STEPPED_FROM_MS: Cell<i64> = const { Cell::new(0) };
    static STILL: Cell<bool> = const { Cell::new(false) };
}

pub fn note_still(still: bool) {
    STILL.with(|cell| cell.set(still));
}

pub fn still() -> bool {
    STILL.with(Cell::get)
}

pub fn now() -> Instant {
    STEPPED.with(|stepped| {
        stepped
            .get()
            .map_or_else(Instant::now, |(base, ahead)| base + ahead)
    })
}

pub fn now_in(cx: &gpui::App) -> Instant {
    STEPPED.with(|stepped| {
        stepped.get().map_or_else(
            || cx.background_executor().now(),
            |(base, ahead)| base + ahead,
        )
    })
}

pub fn now_ms() -> i64 {
    STEPPED.with(|stepped| {
        stepped
            .get()
            .map_or_else(ardia_state::store::now_ms, |(_, ahead)| {
                STEPPED_FROM_MS.with(Cell::get) + ahead.as_millis() as i64
            })
    })
}

pub fn since(at: Instant) -> Duration {
    now().saturating_duration_since(at)
}

pub async fn sleep_until(executor: gpui::BackgroundExecutor, at: Instant) {
    loop {
        let left = at.saturating_duration_since(now());
        if left.is_zero() {
            return;
        }
        executor.timer(left).await;
    }
}

pub fn step_by_hand() {
    STEPPED_FROM_MS.with(|from| from.set(ardia_state::store::now_ms()));
    STEPPED.with(|stepped| stepped.set(Some((Instant::now(), Duration::ZERO))));
}

pub fn advance(by: Duration) {
    STEPPED.with(|stepped| {
        if let Some((base, ahead)) = stepped.get() {
            stepped.set(Some((base, ahead + by)));
        }
    });
}

pub fn run_freely() {
    STEPPED.with(|stepped| stepped.set(None));
}

pub fn stepped() -> bool {
    STEPPED.with(|stepped| stepped.get().is_some())
}

#[cfg(test)]
#[derive(Clone, Copy, PartialEq)]
enum Lexed {
    Code,
    Text,
    Raw(usize),
    Block(usize),
}

#[cfg(test)]
fn declares_an_item(line: &str) -> bool {
    let mut rest = line.trim_start();
    if let Some(after) = rest.strip_prefix("pub") {
        rest = after.trim_start();
        if rest.starts_with('(') {
            rest = rest
                .split_once(')')
                .map_or(rest, |(_, after)| after.trim_start());
        }
    }
    let word: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '!')
        .collect();
    if word == "union" {
        return declares_a_union(&rest[word.len()..]);
    }
    matches!(
        word.as_str(),
        "fn" | "struct"
            | "enum"
            | "impl"
            | "trait"
            | "mod"
            | "const"
            | "static"
            | "type"
            | "use"
            | "extern"
            | "unsafe"
            | "async"
            | "macro_rules!"
            | "let"
    )
}

#[cfg(test)]
fn declares_a_union(after: &str) -> bool {
    let after = after.trim_start();
    let name: String = after
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    let named = name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && !matches!(name.as_str(), "if" | "in" | "as" | "for" | "where");
    let next = after[name.len()..].trim_start();
    named && (next.is_empty() || next.starts_with('{') || next.starts_with('<'))
}

#[cfg(test)]
fn raw_prefix_starts(chars: &[char], r: usize) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let start = match r.checked_sub(1).map(|i| chars[i]) {
        Some('b' | 'c') => r - 1,
        _ => r,
    };
    start == 0 || !ident(chars[start - 1])
}

#[cfg(test)]
fn braces(line: &str, state: &mut Lexed) -> (i32, bool) {
    let chars: Vec<char> = line.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let (mut depth, mut opened, mut i) = (0, false, 0);
    while i < chars.len() {
        let c = chars[i];
        match *state {
            Lexed::Text if c == '\\' => i += 1,
            Lexed::Text if c == '"' => *state = Lexed::Code,
            Lexed::Text => {}
            Lexed::Raw(hashes) => {
                if c == '"' && (1..=hashes).all(|n| at(i + n) == Some('#')) {
                    *state = Lexed::Code;
                    i += hashes;
                }
            }
            Lexed::Block(nested) => {
                if c == '*' && at(i + 1) == Some('/') {
                    *state = if nested == 1 {
                        Lexed::Code
                    } else {
                        Lexed::Block(nested - 1)
                    };
                    i += 1;
                } else if c == '/' && at(i + 1) == Some('*') {
                    *state = Lexed::Block(nested + 1);
                    i += 1;
                }
            }
            Lexed::Code => match c {
                '/' if at(i + 1) == Some('/') => break,
                '/' if at(i + 1) == Some('*') => {
                    *state = Lexed::Block(1);
                    i += 1;
                }
                '"' => *state = Lexed::Text,
                'r' if raw_prefix_starts(&chars, i) => {
                    let hashes = chars[i + 1..].iter().take_while(|h| **h == '#').count();
                    if at(i + 1 + hashes) == Some('"') {
                        *state = Lexed::Raw(hashes);
                        i += 1 + hashes;
                    }
                }
                '\'' if at(i + 1) == Some('\\') => {
                    i = (i + 3..chars.len())
                        .find(|j| chars[*j] == '\'')
                        .unwrap_or(chars.len());
                }
                '\'' if at(i + 2) == Some('\'') => i += 2,
                '{' => {
                    depth += 1;
                    opened = true;
                }
                '(' | '[' => depth += 1,
                '}' | ')' | ']' => depth -= 1,
                _ => {}
            },
        }
        i += 1;
    }
    (depth, opened)
}

#[cfg(test)]
pub(crate) fn production_code(text: &str) -> String {
    let mut kept = String::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if line.trim() != "#[cfg(test)]" {
            kept.push_str(line);
            kept.push('\n');
            continue;
        }
        kept.push('\n');
        while lines
            .next_if(|next| next.trim_start().starts_with("#["))
            .is_some()
        {
            kept.push('\n');
        }
        let mut state = Lexed::Code;
        let mut depth = 0i32;
        let mut opened = false;
        let mut header = None;
        for item in lines.by_ref() {
            let declares = *header.get_or_insert_with(|| declares_an_item(item));
            let (delta, opens) = braces(item, &mut state);
            depth += delta;
            opened |= opens;
            if state == Lexed::Code && depth < 0 {
                kept.push_str(item);
                kept.push('\n');
                break;
            }
            kept.push('\n');
            let end = item.trim_end();
            if state == Lexed::Code
                && depth <= 0
                && (opened || end.ends_with(';') || (!declares && end.ends_with(',')))
            {
                break;
            }
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn element_animations_follow_the_stepped_clock(cx: &mut gpui::TestAppContext) {
        use gpui::{
            Animation, AnimationExt, Context, IntoElement, ParentElement, Render, Styled,
            VisualTestContext, Window, div, px,
        };

        struct Bars;

        impl Render for Bars {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let second = Animation::new(Duration::from_secs(1));
                let bars = [
                    ("once", second.clone().with_max_fps(4.0)),
                    ("loop", second.clone().repeat()),
                    ("synced", second.repeat_synced().with_steps(4)),
                ];
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .children(bars.map(|(id, animation)| {
                        div()
                            .h(px(8.))
                            .bg(gpui::black())
                            .with_animation(id, animation, |bar, t| bar.w(px(8. + 80. * t)))
                    }))
            }
        }

        let (_, visual) = cx.add_window_view(|_, _| Bars);
        let widths = |visual: &mut VisualTestContext| {
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let scale = window.scale_factor();
                let quads = &window.rendered_scene().quads;
                [0., 8., 16.].map(|y| {
                    let bar = quads
                        .iter()
                        .find(|q| {
                            q.bounds.top().0 == y * scale && q.bounds.size.height.0 == 8. * scale
                        })
                        .expect("painted bar");
                    bar.bounds.size.width.0 / scale
                })
            })
        };
        let quarter = Duration::from_millis(250);
        for _ in 0..2 {
            let _clock = crate::tests::support::SteppedClock::start();
            advance(quarter);
            assert_eq!(widths(visual), [8., 8., 28.]);
            advance(quarter);
            assert_eq!(widths(visual), [28., 28., 48.]);
            visual.executor().advance_clock(quarter);
            assert_eq!(widths(visual), [28., 28., 48.]);
            advance(Duration::from_secs(1));
            assert_eq!(widths(visual), [88., 28., 48.]);
        }
        assert_eq!(widths(visual), [8., 8., 48.]);
        visual.executor().advance_clock(quarter);
        assert_eq!(widths(visual), [28., 28., 68.]);

        let _clock = crate::tests::support::SteppedClock::start();
        visual.update(|_, cx| cx.set_reduce_motion(true));
        assert_eq!(widths(visual), [88., 8., 8.]);
    }

    #[test]
    fn a_stepped_clock_moves_only_when_advanced() {
        step_by_hand();
        let start = now();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(now(), start);
        advance(Duration::from_millis(16));
        assert_eq!(since(start), Duration::from_millis(16));
        run_freely();
        assert!(!stepped());
    }

    #[test]
    fn the_guard_reads_production_code_after_a_test_only_helper() {
        let text = "fn a() {}\n#[cfg(test)]\nuse std::x;\n#[cfg(test)]\nfn helper() {\n    Instant::now();\n}\n\nimpl Foo {\n    #[cfg(test)]\n    fn test_only() {\n        Instant::now();\n    }\n    fn prod_method() {\n        wall();\n    }\n}\n\nfn motion() {\n    wall();\n}\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n";
        let kept = production_code(text);
        assert!(kept.contains("fn motion()"));
        assert!(kept.contains("fn prod_method()"));
        assert!(kept.contains("wall();"));
        assert!(!kept.contains("helper"));
        assert!(!kept.contains("test_only"));
        assert!(!kept.contains("Instant::now()"));
        assert!(!kept.contains("mod tests"));
    }

    #[test]
    fn the_guard_keeps_production_code_after_test_only_fields_and_path_modules() {
        let text = "struct Host {\n    a: u8,\n    #[cfg(test)]\n    seen: Vec<u8>,\n    b: u8,\n}\n\nimpl Host {\n    fn tick(&self) {\n        wall();\n    }\n}\n#[cfg(test)]\n#[path = \"x_tests.rs\"]\nmod x_tests;\n\nfn motion() {\n    wall_too();\n}\n#[cfg(test)]\nconst SPAN: u8 =\n    3;\nfn after_const() {}\n#[cfg(test)]\n#[allow(dead_code)]\nfn helper(\n    a: u8,\n) {\n    let _ = format!(\"{a}\");\n}\nfn after_helper() {}\n";
        let kept = production_code(text);
        assert!(kept.contains("b: u8"));
        assert!(kept.contains("wall();"));
        assert!(kept.contains("wall_too();"));
        assert!(kept.contains("fn after_const()"));
        assert!(kept.contains("fn after_helper()"));
        assert!(!kept.contains("seen"));
        assert!(!kept.contains("x_tests"));
        assert!(!kept.contains("SPAN"));
        assert!(!kept.contains("fn helper("));
        let text = "struct Wide {\n    #[cfg(test)]\n    seen: Vec<\n        u8\n    >,\n    b: u8,\n}\nimpl Wide { fn tick(&self) { stamp(); } }\nstruct Last {\n    a: u8,\n    #[cfg(test)]\n    tail: u8\n}\nimpl Last { fn tock(&self) { stamp_too(); } }\n";
        let kept = production_code(text);
        assert!(kept.contains("b: u8"));
        assert!(kept.contains("stamp();"));
        assert!(kept.contains("stamp_too();"));
        assert!(!kept.contains("seen"));
        assert!(!kept.contains("tail"));
        let text = "#[cfg(test)]\nfn generic_helper<\n    T,\n>() {\n    wall();\n}\nfn after_generic() {}\n#[cfg(test)]\npub(crate) struct Pair<\n    A,\n    B,\n> {\n    a: A,\n    b: B,\n}\nfn after_pair() {}\n";
        let kept = production_code(text);
        assert!(kept.contains("fn after_generic()"));
        assert!(kept.contains("fn after_pair()"));
        assert!(!kept.contains("wall();"));
        assert!(!kept.contains("Pair"));
        let text = "fn pick(union: u8) {\n    match union {\n        #[cfg(test)]\n        union if union > 1 => skip(),\n        _ => stamp(),\n    }\n}\n#[cfg(test)]\nunion Bits {\n    a: u8,\n    b: u16,\n}\nfn after_bits() {}\n";
        let kept = production_code(text);
        assert!(kept.contains("_ => stamp(),"));
        assert!(kept.contains("fn after_bits()"));
        assert!(!kept.contains("skip()"));
        assert!(!kept.contains("Bits"));
    }

    #[test]
    fn the_guard_ignores_braces_inside_literals_and_comments() {
        let text = "#[cfg(test)]\nconst OPEN: &str = \"{\";\nfn tick() {\n    wall();\n}\n#[cfg(test)]\nconst SHUT: char = '}';\nfn after_char() {}\n#[cfg(test)]\nconst RAW: &str = r#\"{ \"{\" \"#;\nfn after_raw() {}\n#[cfg(test)]\nconst BYTES: &[u8] = br#\"\" {\"#;\nfn after_bytes() {}\n#[cfg(test)]\nconst C_TEXT: &core::ffi::CStr = cr#\"\" {\"#;\nfn after_c_text() {}\n#[cfg(test)]\nconst PLAIN_BYTES: &[u8] = br\"{\";\nfn after_plain_bytes() {}\n#[cfg(test)]\nconst LONG: &str = \"{\n  still text }\n\";\nfn after_long() {}\n#[cfg(test)]\nfn helper<'a>(x: &'a str) -> &'a str {\n    let _ = '{';\n    x\n}\nfn after_helper() {}\n";
        let kept = production_code(text);
        assert!(kept.contains("wall();"));
        assert!(kept.contains("fn after_char()"));
        assert!(kept.contains("fn after_raw()"));
        assert!(kept.contains("fn after_bytes()"));
        assert!(kept.contains("fn after_c_text()"));
        assert!(kept.contains("fn after_plain_bytes()"));
        assert!(!kept.contains("BYTES"));
        assert!(!kept.contains("C_TEXT"));
        assert!(kept.contains("fn after_long()"));
        assert!(kept.contains("fn after_helper()"));
        assert!(!kept.contains("OPEN"));
        assert!(!kept.contains("SHUT"));
        assert!(!kept.contains("RAW"));
        assert!(!kept.contains("still text"));
        assert!(!kept.contains("fn helper"));
    }

    #[gpui::test]
    fn a_motion_deadline_waits_for_the_motion_clock_not_the_executor(
        cx: &mut gpui::TestAppContext,
    ) {
        step_by_hand();
        let at = now() + Duration::from_millis(300);
        let done = std::rc::Rc::new(Cell::new(false));
        let reached = done.clone();
        let executor = cx.executor();
        cx.spawn(async move |_| {
            sleep_until(executor, at).await;
            reached.set(true);
        })
        .detach();
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        let early = done.get();
        advance(Duration::from_millis(300));
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        run_freely();
        assert!(
            !early,
            "the executor passing the deadline alone does not end the wait"
        );
        assert!(
            done.get(),
            "the wait ends once the motion clock reaches the deadline"
        );
    }

    const MEASURES_REAL_TIME: &[&str] = &[
        "sidebar/motion_clock.rs",
        "press_telemetry.rs",
        "launch_frames.rs",
        "content/stop_breathing.rs",
        "settings/section_telemetry.rs",
        "settings/updates.rs",
        "window/swipe_tracker.rs",
    ];

    fn reads_the_wall_clock(product: &str) -> bool {
        product.contains("Instant::now") || product.contains(".elapsed()")
    }

    fn stamps_a_toast_with_the_wall_clock(product: &str) -> bool {
        product.split(';').any(|statement| {
            (statement.contains("popovers::toast::") || statement.contains("hold.press("))
                && statement.contains("store::now_ms()")
        })
    }

    fn production_sources(dir: &std::path::Path, src: &std::path::Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("the source folder") {
            let path = entry.expect("a source entry").path();
            let rel = path
                .strip_prefix(src)
                .expect("inside src")
                .to_string_lossy()
                .replace('\\', "/");
            if path.is_dir() {
                if rel != "tests" {
                    production_sources(&path, src, out);
                }
            } else if rel.ends_with(".rs") && !rel.ends_with("_tests.rs") {
                out.push(rel);
            }
        }
    }

    #[test]
    fn ui_motion_reads_the_motion_clock_so_tests_can_step_it() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        production_sources(&src, &src, &mut files);
        files.sort();
        assert!(files.len() > 100, "the walk found the crate's sources");
        let offenders: Vec<&String> = files
            .iter()
            .filter(|file| !MEASURES_REAL_TIME.contains(&file.as_str()))
            .filter(|file| {
                let text = std::fs::read_to_string(src.join(file)).expect("the source");
                reads_the_wall_clock(&production_code(&text))
            })
            .collect();
        let wall_stamped_toasts: Vec<&String> = files
            .iter()
            .filter(|file| {
                let text = std::fs::read_to_string(src.join(file)).expect("the source");
                stamps_a_toast_with_the_wall_clock(&production_code(&text))
            })
            .collect();
        assert!(
            wall_stamped_toasts.is_empty(),
            "these stamp a toast or its hold with ardia_state::store::now_ms(); the toast stack animates on motion_clock::now_ms(), so stamp with that: {wall_stamped_toasts:?}"
        );
        assert!(
            offenders.is_empty(),
            "these read the wall clock (Instant::now or .elapsed()); use motion_clock::now() and motion_clock::since(..) so a film that steps the clock draws the same frame every run: {offenders:?}"
        );
        for file in MEASURES_REAL_TIME {
            let text = std::fs::read_to_string(src.join(file)).expect("an allowed source");
            assert!(
                reads_the_wall_clock(&production_code(&text)),
                "{file} no longer reads the wall clock; drop it from MEASURES_REAL_TIME"
            );
        }
    }
}
