use std::time::Duration;

use ardia_shell::ConsoleLevel;
use gpui::{
    AnyElement, App, Context, Hsla, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Task, Window, div, px,
};

use super::model::{
    InspectorAction, InspectorSnapshot, PluginSection, ProcessRow, SlotRow, format_bytes,
    format_ms, snapshot, source,
};

use crate::chrome_slots::inspection;
use crate::look::Palette;

pub const REFRESH: Duration = Duration::from_millis(500);
pub const CONSOLE_SHOWN: usize = 30;
pub const ACCESS_SHOWN: usize = 12;
pub const TAIL_SHOWN: usize = 6;

pub struct PluginInspectorView {
    snapshot: InspectorSnapshot,
    hovered: Option<u64>,
    inspection: inspection::Inspection,
    _refresh: Task<()>,
}

impl PluginInspectorView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let refresh = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                if this.update(cx, |view, cx| view.refresh(cx)).is_err() {
                    break;
                }
            }
        });
        cx.on_release(|view: &mut PluginInspectorView, cx| {
            inspection::reset(cx);
            if view.hovered.take().is_some() {
                crate::chrome_slots::set_highlight(None, cx);
            }
        })
        .detach();
        let mut view = PluginInspectorView {
            snapshot: InspectorSnapshot::default(),
            hovered: None,
            inspection: inspection::state(),
            _refresh: refresh,
        };
        view.snapshot = collect(cx);
        view
    }

    pub fn snapshot(&self) -> &InspectorSnapshot {
        &self.snapshot
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let next = collect(cx);
        let inspect = inspection::state();
        if next != self.snapshot || self.inspection != inspect {
            self.inspection = inspect;
            self.snapshot = next;
            cx.notify();
        }
    }

    pub fn hover(&mut self, contribution: Option<u64>, cx: &mut Context<Self>) {
        if self.hovered == contribution {
            return;
        }
        self.hovered = contribution;
        crate::chrome_slots::set_highlight(contribution, cx);
        cx.notify();
    }

    pub fn toggle_mute(&mut self, contribution: u64, cx: &mut Context<Self>) {
        let muted = crate::chrome_slots::contribution_muted(contribution, cx);
        crate::chrome_slots::set_contribution_muted(contribution, !muted, cx);
        self.refresh(cx);
    }

    pub fn act(&mut self, action: InspectorAction, cx: &mut Context<Self>) {
        match action {
            InspectorAction::ExitSafeMode => {
                if !crate::chrome_slots::exit_safe_mode(cx) {
                    request_from_source(false, cx);
                }
            }
            InspectorAction::EnterSafeMode => {
                if !crate::chrome_slots::enter_safe_mode(cx) {
                    request_from_source(true, cx);
                }
            }
            other => {
                if let Some(source) = source(cx) {
                    source.act(other, cx);
                }
            }
        }
        self.refresh(cx);
    }
}

fn request_from_source(on: bool, cx: &mut App) {
    if let Some(source) = source(cx) {
        source.request_safe_mode(on, cx);
    }
}

fn collect(cx: &App) -> InspectorSnapshot {
    let report = source(cx)
        .map(|source| source.report(cx))
        .unwrap_or_default();
    snapshot(report, cx)
}

fn button(
    id: impl Into<SharedString>,
    label: &'static str,
    color: Hsla,
    p: &Palette,
    cx: &mut Context<PluginInspectorView>,
    on: impl Fn(&mut PluginInspectorView, &mut Context<PluginInspectorView>) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(p.divider)
        .text_color(color)
        .text_size(px(crate::primitives::tokens::type_size::caption()))
        .cursor_pointer()
        .hover({
            let fill = p.divider;
            move |style| style.bg(fill)
        })
        .child(crate::i18n::t(label))
        .on_click(cx.listener(move |view, _, _, cx| on(view, cx)))
        .into_any_element()
}

fn heading(text: impl Into<SharedString>, p: &Palette) -> AnyElement {
    div()
        .pt(px(8.0))
        .pb(px(2.0))
        .text_size(px(crate::primitives::tokens::type_size::caption()))
        .text_color(p.text_secondary)
        .child(text.into())
        .into_any_element()
}

fn line(text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div()
        .text_size(px(crate::primitives::tokens::type_size::caption()))
        .text_color(color)
        .truncate()
        .child(text.into())
        .into_any_element()
}

fn process_row(
    plugin: &str,
    runtime: u64,
    row: &ProcessRow,
    p: &Palette,
    cx: &mut Context<PluginInspectorView>,
) -> AnyElement {
    let cpu = row
        .cpu_percent
        .map_or_else(|| "–".to_owned(), |cpu| format!("{cpu:.1}%"));
    let rss = row.rss_bytes.map_or_else(|| "–".to_owned(), format_bytes);
    let summary = format!("{}  {}  CPU {cpu}  RSS {rss}", row.pid, row.argv.join(" "));
    let kill_plugin = plugin.to_owned();
    let process = row.id;
    let tail = row.tail.iter().rev().take(TAIL_SHOWN).rev().map(|tail| {
        let color = if tail.stream == super::model::Stream::Stderr {
            p.warning
        } else {
            p.text_secondary
        };
        line(format!("{}  {}", tail.stream.as_str(), tail.text), color)
    });
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(line(summary, p.text)))
                .child(button(
                    format!("inspector-kill:{plugin}:{runtime}:{process}"),
                    "Kill",
                    p.destructive,
                    p,
                    cx,
                    move |view, cx| {
                        view.act(
                            InspectorAction::Kill {
                                plugin: kill_plugin.clone(),
                                runtime,
                                process,
                            },
                            cx,
                        )
                    },
                )),
        )
        .children(tail)
        .into_any_element()
}

fn slot_row(
    row: &SlotRow,
    hovered: bool,
    p: &Palette,
    cx: &mut Context<PluginInspectorView>,
) -> AnyElement {
    let contribution = row.contribution;
    let state = if row.muted {
        "muted"
    } else if row.shadowed {
        "shadowed"
    } else {
        "live"
    };
    let label = format!("{}  {}  {}  {state}", row.place, row.mode, row.priority);
    let hover_id = SharedString::from(format!("inspector-slot:{contribution}"));
    div()
        .id(hover_id.clone())
        .debug_selector(move || hover_id.to_string())
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .mx(px(-4.0))
        .px(px(4.0))
        .rounded(px(4.0))
        .when_hovered(hovered, p.divider)
        .on_hover(cx.listener(move |view, entered: &bool, _, cx| {
            view.hover(entered.then_some(contribution), cx)
        }))
        .child(div().flex_1().min_w_0().child(line(
            label,
            if row.muted { p.text_secondary } else { p.text },
        )))
        .child(button(
            format!("inspector-mute:{contribution}"),
            if row.muted { "Unmute" } else { "Mute" },
            p.accent,
            p,
            cx,
            move |view, cx| view.toggle_mute(contribution, cx),
        ))
        .into_any_element()
}

trait HoverFill {
    fn when_hovered(self, hovered: bool, fill: Hsla) -> Self;
}

impl HoverFill for gpui::Stateful<gpui::Div> {
    fn when_hovered(self, hovered: bool, fill: Hsla) -> Self {
        if hovered { self.bg(fill) } else { self }
    }
}

fn plugin_card(
    section: &PluginSection,
    hovered: Option<u64>,
    p: &Palette,
    cx: &mut Context<PluginInspectorView>,
) -> AnyElement {
    let report = &section.report;
    let id = report.id.clone();
    let reload_id = id.clone();
    let disable_id = id.clone();
    let status = if report.running { "running" } else { "paused" };
    let reloaded = report
        .last_reload_ms
        .map(|ms| format!("  ·  last reload {}", format_ms(ms)))
        .unwrap_or_default();
    let mut body: Vec<AnyElement> = vec![
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .text_color(p.text)
                    .truncate()
                    .child(format!(
                        "{} {}  ·  {status}{reloaded}",
                        report.name, report.version
                    )),
            )
            .child(button(
                format!("inspector-reload:{id}"),
                "Reload",
                p.accent,
                p,
                cx,
                move |view, cx| view.act(InspectorAction::Reload(reload_id.clone()), cx),
            ))
            .child(button(
                format!("inspector-disable:{id}"),
                "Disable",
                p.destructive,
                p,
                cx,
                move |view, cx| view.act(InspectorAction::Disable(disable_id.clone()), cx),
            ))
            .into_any_element(),
    ];
    body.extend(
        report
            .problems
            .iter()
            .map(|problem| line(problem.clone(), p.destructive)),
    );
    body.push(heading(
        format!("Processes ({})", report.processes.len()),
        p,
    ));
    for row in &report.processes {
        body.push(process_row(&report.id, report.runtime, row, p, cx));
    }
    body.push(heading(
        format!("Slots & docks ({})", section.slots.len()),
        p,
    ));
    for row in &section.slots {
        body.push(slot_row(row, hovered == Some(row.contribution), p, cx));
    }
    body.push(heading(
        format!(
            "Extensions ({})  ·  scripts {}  ·  styles {}  ·  bridge clients {}",
            report.extensions.len(),
            report.scripts.len(),
            report.styles.len(),
            report.bridge_clients
        ),
        p,
    ));
    for extension in &report.extensions {
        body.push(line(
            format!(
                "{}  {}  {}",
                extension.name, extension.id, extension.profile
            ),
            p.text,
        ));
    }
    for matched in report.scripts.iter().chain(report.styles.iter()) {
        body.push(line(matched.clone(), p.text_secondary));
    }
    body.push(heading("View render time", p));
    for view in &report.views {
        body.push(line(
            format!(
                "{}  last {}  avg {}  peak {}  ({} renders)",
                view.view,
                format_ms(view.last_ms),
                format_ms(view.average_ms),
                format_ms(view.peak_ms),
                view.renders
            ),
            p.text,
        ));
    }
    if !report.access_counts.is_empty() || !report.access_log.is_empty() {
        let totals: Vec<String> = report
            .access_counts
            .iter()
            .map(|row| format!("{} {}", row.domain, row.calls))
            .collect();
        body.push(heading(
            if totals.is_empty() {
                "Access activity".to_owned()
            } else {
                format!("Access activity  ·  {}", totals.join(" · "))
            },
            p,
        ));
        for row in report.access_log.iter().rev().take(ACCESS_SHOWN).rev() {
            body.push(line(
                format!("{}  [{}]  {}", row.at_ms, row.domain, row.detail),
                p.text_secondary,
            ));
        }
    }
    body.push(heading(format!("Console ({})", report.console.len()), p));
    for row in report.console.iter().rev().take(CONSOLE_SHOWN).rev() {
        let color = match row.level {
            ConsoleLevel::Error => p.destructive,
            ConsoleLevel::Warn => p.warning,
            ConsoleLevel::Debug => p.text_secondary,
            ConsoleLevel::Log => p.text,
        };
        body.push(line(format!("{}  {}", row.at_ms, row.message), color));
    }
    div()
        .id(SharedString::from(format!(
            "inspector-plugin:{}",
            report.id
        )))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(p.card)
        .border_1()
        .border_color(p.divider)
        .children(body)
        .into_any_element()
}

impl Render for PluginInspectorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &crate::alert::default_palette(window.appearance());
        let banner = self.snapshot.safe_mode.clone();
        let latched = self.snapshot.latched || banner.is_some();
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .text_size(px(crate::primitives::tokens::type_size::title()))
                    .text_color(p.text)
                    .child(crate::i18n::t("Plugin Inspector")),
            )
            .children((!latched).then(|| {
                button(
                    "inspector-pick",
                    if self.inspection.picking {
                        "Cancel pick"
                    } else {
                        "Pick UI"
                    },
                    p.accent,
                    p,
                    cx,
                    |view, cx| {
                        inspection::change(
                            inspection::Inspection {
                                picking: !inspection::picking(),
                                ..Default::default()
                            },
                            cx,
                        );
                        view.refresh(cx);
                    },
                )
            }))
            .child(if latched {
                button(
                    "inspector-exit-safe-mode",
                    "Exit Safe Mode",
                    p.accent,
                    p,
                    cx,
                    |view, cx| view.act(InspectorAction::ExitSafeMode, cx),
                )
            } else {
                button(
                    "inspector-enter-safe-mode",
                    "Safe Mode",
                    p.destructive,
                    p,
                    cx,
                    |view, cx| view.act(InspectorAction::EnterSafeMode, cx),
                )
            });
        let hovered = self.hovered;
        let cards: Vec<AnyElement> = self
            .snapshot
            .plugins
            .clone()
            .iter()
            .map(|section| plugin_card(section, hovered, p, cx))
            .collect();
        let empty = cards.is_empty();
        div()
            .id("plugin-inspector")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(16.0))
            .bg(p.panel)
            .overflow_y_scroll()
            .child(header)
            .children(self.inspection.picking.then(|| {
                line(
                    "Click a control in a regular browser window to inspect its slot.",
                    p.text_secondary,
                )
            }))
            .children(self.inspection.selected.as_ref().map(|selected| {
                let slot = selected.slot;
                let key = selected
                    .key
                    .as_deref()
                    .filter(|_| slot.accepts_key())
                    .map(|id| format!("   ·   {id}"))
                    .unwrap_or_default();
                let muted = crate::chrome_slots::muted(slot);
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(line(format!("{}{key}", slot.as_str()), p.text)),
                    )
                    .child(button(
                        "inspector-dim",
                        if self.inspection.dim {
                            "Restore opacity"
                        } else {
                            "Dim"
                        },
                        p.accent,
                        p,
                        cx,
                        |view, cx| {
                            let mut state = inspection::state();
                            state.dim = !state.dim;
                            inspection::change(state, cx);
                            view.refresh(cx);
                        },
                    ))
                    .child(button(
                        "inspector-mute-slot",
                        if muted { "Unmute slot" } else { "Mute slot" },
                        p.accent,
                        p,
                        cx,
                        move |view, cx| {
                            crate::chrome_slots::set_muted(slot, !muted, cx);
                            view.refresh(cx);
                            cx.notify();
                        },
                    ))
                    .child(button(
                        "inspector-clear",
                        "Done",
                        p.text_secondary,
                        p,
                        cx,
                        |view, cx| {
                            inspection::reset(cx);
                            view.refresh(cx);
                        },
                    ))
            }))
            .children(banner.map(|banner| {
                div()
                    .id("inspector-safe-mode-banner")
                    .debug_selector(|| "inspector-safe-mode-banner".into())
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(p.warning.opacity(0.15))
                    .text_color(p.text)
                    .text_size(px(crate::primitives::tokens::type_size::small()))
                    .child(banner)
            }))
            .children(empty.then(|| line("No Plugins v3 plugins are installed.", p.text_secondary)))
            .children(cards)
    }
}
