use ardia_state::live::LiveCommand;
use ardia_state::live::query::{PullRequestQuery, UnknownTerm};
use ardia_theme::tokens::space;
use gpui::{
    AnyElement, Context, Entity, IntoElement, ParentElement, Styled, Subscription, Window, div,
    prelude::*,
};

use super::{PeopleLayer, actions, sheet_frame};
use crate::i18n::tf;
use crate::look::Palette;
use crate::primitives::controls::text_field;
use crate::primitives::sheets::dialog_title;
use crate::primitives::text_editing::Substitutions;
use crate::primitives::text_input::{InputEvent, InputStyle, TextInput, focus_input};
use crate::primitives::tokens::{line_height, type_size};
use crate::scale::px;

pub(super) struct FilterSheet {
    folder: String,
    pub(super) input: Entity<TextInput>,
    unknown: Option<UnknownTerm>,
    _input: Subscription,
}

impl PeopleLayer {
    pub(super) fn open_live_filter(
        &mut self,
        folder: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(query) = self
            .host
            .live()
            .and_then(|l| l.folders.get(&folder).map(|f| f.query.clone()))
        else {
            return;
        };
        let p = self.look(window).p;
        let input = cx.new(|cx| TextInput::new("draft:false org:name -repo:owner/name", cx));
        input.update(cx, |input, cx| {
            input.set_style(InputStyle::palette(&p), cx);
            input.set_substitutions(
                Substitutions {
                    smart_insert: false,
                    ..Substitutions::default()
                },
                cx,
            );
            input.set_text(query, true, cx);
        });
        let subscription = cx.subscribe_in(&input, window, |layer, _, event, _, cx| match event {
            InputEvent::Submit(_) => layer.submit_filter(cx),
            InputEvent::Cancel => layer.close(cx),
            InputEvent::Changed { .. } => {
                if let Some(sheet) = layer.filter.as_mut()
                    && sheet.unknown.take().is_some()
                {
                    cx.notify();
                }
            }
            _ => {}
        });
        self.remember_opener(window, cx);
        focus_input(&input, window, cx);
        self.filter = Some(FilterSheet {
            folder,
            input,
            unknown: None,
            _input: subscription,
        });
    }

    fn submit_filter(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.filter.as_mut() else {
            return;
        };
        let query = sheet.input.read(cx).text().trim().to_owned();
        match PullRequestQuery::parse(&query) {
            Ok(_) => {
                let folder = sheet.folder.clone();
                self.filter = None;
                self.host
                    .live_command(LiveCommand::SetQuery { folder, query });
            }
            Err(unknown) => sheet.unknown = Some(unknown),
        }
        cx.notify();
    }

    pub(super) fn render_filter(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sheet = self.filter.as_ref()?;
        sheet.input.update(cx, |input, cx| {
            input.set_style(InputStyle::palette(p), cx);
        });
        let problem = sheet.unknown.as_ref().map(|UnknownTerm(term)| {
            div()
                .text_size(px(type_size::small()))
                .line_height(px(line_height::body()))
                .text_color(p.destructive)
                .child(tf(
                    "Ardia doesn't know the filter {term}.",
                    &[("term", term)],
                ))
        });
        Some(sheet_frame(
            "filter-live-folder",
            p,
            cx,
            vec![
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::L))
                    .child(dialog_title(
                        "Custom Filter",
                        Some(
                            "Shows pull requests that match draft:, org:, user:, repo: and author:, as in GitHub's search. Put - in front to leave matches out.".into(),
                        ),
                        None,
                        p,
                    ))
                    .child(text_field(&sheet.input, p, false))
                    .children(problem)
                    .into_any_element(),
                actions(
                    p,
                    ("filter-cancel", "Cancel"),
                    ("filter-confirm", "Filter"),
                    cx.listener(|layer, _, _, cx| layer.close(cx)),
                    cx.listener(|layer, _, _, cx| layer.submit_filter(cx)),
                ),
            ],
        ))
    }
}
