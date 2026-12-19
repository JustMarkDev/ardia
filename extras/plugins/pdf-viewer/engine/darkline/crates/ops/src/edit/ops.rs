//! Operations: values that describe one edit. Applying one changes the document's overlay; the
//! document keeps the list, so undo is rebuilding without the last one.

use super::{AssembleOptions, EditDoc, Pick, StampSpec};
use crate::pdf::{Data, Dict, Obj, Ref, StreamObj};
use reader_core::Result;

/// An image's new pixels (already encoded), replacing image object `image`.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ReplaceImage {
    pub image: Ref,
    pub width: u32,
    pub height: u32,
    pub gray: bool,
    /// JPEG bytes (in memory or spilled to a file).
    pub data: Data,
}

/// Serializable, so a recovery journal can keep the edits not yet saved (`super::journal`).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum Op {
    /// Rotate pages (0-based) by a multiple of 90 degrees, or set their rotation.
    Rotate { pages: Vec<usize>, degrees: i32, absolute: bool },
    /// Set crop boxes: page-space rectangles (points from the displayed top-left).
    Crop { boxes: Vec<(usize, [f64; 4])> },
    /// Give pages their whole media box again (no crop).
    Uncrop { pages: Vec<usize> },
    /// Put pages on other paper: `size` in points (its orientation follows each page's).
    Resize { pages: Vec<usize>, size: [f64; 2], fit: super::crop::Fit },
    /// Change the info dictionary: `Some` sets, `None` removes; `clear` starts empty;
    /// `strip_xmp` removes the XMP packet.
    SetMetadata { changes: Vec<(String, Option<String>)>, clear: bool, strip_xmp: bool },
    /// Draw text on pages.
    Stamp { items: Vec<(usize, String)>, spec: StampSpec },
    /// Insert blank pages before page `at` (0-based, the page count to append), each `size`
    /// points (see [`super::blank`]).
    InsertBlank { at: usize, count: usize, size: [f64; 2] },
    /// Draw shapes on page `page` (0-based), page space (see [`super::draw`]).
    Draw { page: usize, items: Vec<super::draw::DrawItem> },
    /// Set a box of text on page `page` (0-based), page space (see [`super::draw`]).
    AddText { page: usize, item: super::fonts::TextBox },
    /// Remove what is under areas (see [`super::redact`]).
    Redact {
        areas: Vec<(usize, Vec<[f64; 4]>)>,
        images: Vec<super::RedactImage>,
        fill: Option<[f64; 3]>,
        /// The text removed: form values, alternate texts (and, when `remove_hidden`, outline titles
        /// and metadata) holding it go too.
        terms: Vec<String>,
        remove_hidden: bool,
    },
    /// Replace the page list: pages of any source, in any order, repeated or rotated.
    SetPages { picks: Vec<Pick>, options: AssembleOptions },
    /// Replace image objects (recompression).
    ReplaceImages(Vec<ReplaceImage>),
    /// Add a markup annotation to a page; `id` is its unique name and `date` a PDF date
    /// (`annots::stamp`), kept here so undo and redo rebuild the same objects.
    AddMarkup { page: usize, markup: super::annots::Markup, id: String, date: String },
    /// Change a markup annotation.
    EditMarkup { page: usize, annot: Ref, markup: super::annots::Markup, date: String },
    /// Remove annotations from pages.
    DeleteAnnots { items: Vec<(usize, Ref)> },
    /// Add a link annotation to a page (see [`super::links`]).
    AddLink { page: usize, spec: super::links::LinkSpec },
    /// Add a sound annotation playing a WAV file (see [`super::media_author`]).
    AddSound { spec: super::media_author::SoundAnnotSpec },
    /// Add a screen annotation playing an embedded audio file (see [`super::media_author`]).
    AddScreenMedia { spec: super::media_author::ScreenMediaSpec },
    /// Change a link's area and what it does.
    EditLink { page: usize, annot: Ref, spec: super::links::LinkSpec },
    /// Remove links from their pages.
    DeleteLinks { items: Vec<(usize, Ref)> },
    /// Put a signature on a page (see [`super::sign`]): `rect` in page space.
    AddSignature { page: usize, rect: [f64; 4], sig: super::sign::Signature, id: String, date: String },
    /// Put a stamp on a page (see [`super::stamps`]): centred on `center` (page space), `width`
    /// points wide before it's turned `angle` degrees clockwise; `author` its `/T`.
    AddStamp { page: usize, center: [f64; 2], width: f64, angle: f64, look: super::stamps::Look, author: String, id: String, date: String },
    /// Turn a stamp placed here to `angle` degrees clockwise, about its centre.
    TurnStamp { page: usize, annot: Ref, angle: f64, date: String },
    /// Draw a stamp placed here at `opacity` (0.05 to 1).
    StampOpacity { page: usize, annot: Ref, opacity: f64, date: String },
    /// Move or resize an annotation (a signature, any stamp): `rect` in page space.
    SetAnnotRect { page: usize, annot: Ref, rect: [f64; 4], date: String },
    /// Add an image to a page, filling `rect` (page space), marked `id` (see [`super::picture`]).
    AddImage {
        page: usize,
        rect: [f64; 4],
        image: super::picture::ImageData,
        id: String,
        /// Turned, faded, beneath, in a layer (defaults keep older journals readable).
        #[serde(default)]
        opts: super::picture::PlaceOpts,
    },
    /// Move or resize an added image.
    MoveImage { page: usize, id: String, rect: [f64; 4] },
    /// Remove an added image.
    RemoveImage { page: usize, id: String },
    /// Move or resize image `index` that page `page` draws to fill `rect` (page space; see
    /// [`super::page_images`]).
    MovePageImage { page: usize, index: usize, rect: [f64; 4] },
    /// New pixels for image `index` that page `page` draws, in the same place (see
    /// [`super::page_images`]).
    ReplacePageImage { page: usize, index: usize, image: super::picture::ImageData },
    /// Remove image `index` that page `page` draws.
    RemovePageImage { page: usize, index: usize },
    /// Place page `src_page` (0-based) of `bytes` on page `page`, filling `rect` (page space), as
    /// vectors and text (see [`super::artwork`]).
    PlacePdfPage {
        page: usize,
        #[serde(with = "crate::util::b64_arc")]
        bytes: std::sync::Arc<Vec<u8>>,
        src_page: usize,
        rect: [f64; 4],
        #[serde(default)]
        opts: super::picture::PlaceOpts,
    },
    /// Place an SVG on page `page`, filling `rect` (page space), drawn as vectors (see
    /// [`super::artwork`]).
    PlaceSvg {
        page: usize,
        #[serde(with = "crate::util::b64_arc")]
        bytes: std::sync::Arc<Vec<u8>>,
        rect: [f64; 4],
        #[serde(default)]
        opts: super::picture::PlaceOpts,
    },
    /// New pages, one per image, sized to it and showing it unchanged, inserted before page `at`
    /// into the document's own page tree (see [`super::images::insert`]).
    InsertImages { at: usize, images: Vec<super::picture::ImageData> },
    /// Scanned pages, each one image as the scan pipeline encoded it, inserted before page `at`
    /// into the document's own page tree (see [`super::scan`]). One scan run is one of these.
    InsertScans { at: usize, pages: Vec<super::scan::ScanPage> },
    /// Invisible text over page `page` (recognised words), so it can be searched and selected.
    AddTextLayer { page: usize, words: Vec<super::scan::LayerWord> },
    /// Change the text of run `index` of page `page` (see [`super::text`]). With `font`, the run
    /// is set in that face at the size and place it had (it can't be edited as its own font).
    EditText {
        page: usize,
        index: usize,
        text: String,
        #[serde(default)]
        font: Option<super::fonts::FontSpec>,
    },
    /// Set a block of page `page`'s text (its lines' boxes, page space from the top) anew as a
    /// paragraph saying `text` (see [`super::text::edit_block`]).
    EditBlock {
        page: usize,
        lines: Vec<[f64; 4]>,
        text: String,
        /// What it does where it grows past the room it can make below it.
        #[serde(default)]
        grow: super::text::Grow,
    },
    /// Close up the space an edit left below a block of page `page` (its lines' boxes now, and
    /// their leading as they were): the text below it pulled up `by` (see [`super::text::close_up`]).
    CloseUp { page: usize, lines: Vec<[f64; 4]>, by: f64, leading: f64 },
    /// Fill form fields (see [`super::forms`]).
    SetFields { values: Vec<(Ref, super::forms::Value)> },
    /// Change form fields as one edit: values, formatted appearances, visibility, flags, colours,
    /// size, captions and choices (see [`super::forms::FieldChange`]).
    UpdateForm { changes: Vec<super::forms::FieldChange>, clear_need_appearances: bool },
    /// Remove the document's scripts: `/Names /JavaScript`, JavaScript actions (open, additional
    /// and annotation), the calculation order and the XFA form.
    StripScripts,
    /// Add, replace (`Some`) or remove (`None`) the document script called `name`.
    SetDocScript { name: String, code: Option<String> },
    /// Set (`Some`) or remove (`None`) page `page`'s (0-based) open or close script.
    SetPageScript { page: usize, event: super::script_author::PageScriptEvent, code: Option<String> },
    /// Set (`Some`) or remove (`None`) a field's or button's script.
    SetFieldScript { field: String, event: super::script_author::FieldScriptEvent, code: Option<String> },
    /// Set the form's calculation order to these field names; empty removes it.
    SetCalculationOrder { fields: Vec<String> },
    /// Add form fields (see [`super::form_author`]).
    AddFields { specs: Vec<super::form_author::FieldSpec> },
    /// Change a form field's name, label, box, flags, choices or look.
    EditField { name: String, patch: super::form_author::FieldPatch },
    /// Add another widget (another page's copy) for field `name`: `rect` in page space.
    AddFieldWidget {
        name: String,
        page: usize,
        rect: [f64; 4],
        look: Option<super::form_author::LookPatch>,
        #[serde(default)]
        hidden: Option<bool>,
    },
    /// Set `/Tabs` on these pages: the order Tab moves through their widgets.
    SetTabOrder { pages: Vec<usize>, order: super::form_author::TabOrder },
    /// Set (`Some`) or remove (`None`) the transition into these pages (0-based).
    SetPageTransition { pages: Vec<usize>, transition: Option<reader_core::PageTransition> },
    /// Set (`Some`, seconds) or remove (`None`) how long these pages stay up before an automatic
    /// advance.
    SetPageDuration { pages: Vec<usize>, seconds: Option<f32> },
    /// Remove form fields and their widgets.
    DeleteFields { names: Vec<String> },
    /// Bake form widgets into the pages' content (all pages when `pages` is None).
    FlattenForm { pages: Option<Vec<usize>> },
    /// Bake form widgets and/or non-link annotations into page content (all pages when `pages` is None).
    Flatten { forms: bool, annotations: bool, pages: Option<Vec<usize>> },
    /// True vector Form XObject N-up or saddle-stitch booklet imposition.
    Impose { spec: super::impose::ImposeSpec },
    /// Expand page boxes by [top, right, bottom, left] points, keeping text/vectors intact.
    ExpandPages { pages: Vec<usize>, add: [f64; 4], centre: bool },
    /// Remove selected structured watermarks/stamps by deterministic id.
    RemoveWatermarks { ids: Vec<String> },
    /// Add 6-slot running headers and footers with Unicode fallback.
    HeaderFooter { spec: super::stamp::HeaderFooterSpec },
    /// Convert pages (vectors, text colors, images, optional markup) to true greyscale.
    Greyscale { pages: Option<Vec<usize>>, include_markup: bool },
    /// Replace the outline (bookmarks) with this tree (see [`super::outline`]).
    SetOutline { items: Vec<super::outline::Entry> },
    /// Add a layer (an optional content group), shown or hidden, locked or not.
    AddLayer { spec: super::layers::LayerSpec },
    /// Change a layer, by object id (`"12 0"`) or exact name.
    EditLayer { layer: String, patch: super::layers::LayerPatch },
    /// Remove a layer from the document's lists, by id or name.
    DeleteLayer { layer: String },
    /// Put the layers in this order in the default configuration.
    SetLayerOrder { layers: Vec<String> },
    /// Put everything page `page` draws in a layer, by id or name.
    AssignContentLayer { page: usize, layer: String },
    /// Embed a file, in the document's list or as a page's paperclip.
    AddAttachment { spec: super::attachments::AttachmentSpec },
    /// Remove an attachment (and any file attachment annotation naming it).
    RemoveAttachment { name: String },
    /// Add (or replace) named destinations, keeping the entries not named.
    SetDests { dests: Vec<super::catalog::NamedDest>, replace: bool },
    /// Remove named destinations by name.
    DeleteDests { names: Vec<String> },
    /// Set the page labels (empty removes them).
    SetPageLabels { ranges: Vec<super::catalog::PageLabelRange> },
    /// Set what opening the document does, or remove it.
    SetOpenAction { action: super::catalog::OpenAction },
    /// Set how a viewer presents the document.
    SetViewerSettings { settings: super::catalog::ViewerSettings },
}

/// What applying an operation produced, for reports.
#[derive(Clone, Debug, Default)]
pub enum OpResult {
    #[default]
    None,
    /// Page-space boxes of stamps.
    Boxes(Vec<[f64; 4]>),
    Redacted(super::RedactReport),
    /// The annotation added.
    Annot(Ref),
    /// How edited text was set.
    Text(super::text::Setting),
    /// The objects added (form fields).
    Refs(Vec<Ref>),
    /// How many items an operation changed (fields removed, widgets flattened).
    Count(usize),
}

impl Op {
    /// Whether the operation removes data, and so may only be saved by rewriting: an appended
    /// update leaves the old objects in the file, where anyone can recover them.
    pub fn removes_data(&self) -> Option<&'static str> {
        match self {
            Op::Redact { .. } => Some("redaction"),
            Op::SetMetadata { changes, clear, strip_xmp } if *clear || *strip_xmp || changes.iter().any(|(_, v)| v.is_none()) => Some("removing metadata"),
            Op::SetPages { .. } => Some("removing pages"),
            Op::DeleteAnnots { .. } | Op::DeleteLinks { .. } => Some("removing annotations"),
            Op::DeleteFields { .. } => Some("removing form fields"),
            Op::StripScripts => Some("removing document scripts"),
            Op::SetDocScript { code: None, .. } => Some("removing a document script"),
            Op::SetPageScript { code: None, .. } => Some("removing a page script"),
            Op::SetFieldScript { code: None, .. } => Some("removing a field script"),
            Op::SetCalculationOrder { fields } if fields.is_empty() => Some("removing the calculation order"),
            Op::FlattenForm { .. } => Some("flattening form fields"),
            Op::Flatten { .. } => Some("flattening forms and annotations"),
            Op::Impose { .. } => Some("imposing pages onto sheets"),
            Op::RemoveWatermarks { .. } => Some("removing watermarks"),
            Op::Greyscale { .. } => Some("converting pages to greyscale"),
            Op::DeleteLayer { .. } => Some("removing layers"),
            Op::RemoveAttachment { .. } => Some("removing attachments"),
            Op::DeleteDests { .. } => Some("removing destinations"),
            Op::SetPageLabels { ranges } if ranges.is_empty() => Some("removing page labels"),
            Op::SetOpenAction { action: super::catalog::OpenAction::Clear } => Some("removing the open action"),
            Op::SetPageTransition { transition: None, .. } | Op::SetPageDuration { seconds: None, .. } => Some("removing page timing"),
            _ => None,
        }
    }

    pub(crate) fn apply(&self, d: &mut EditDoc) -> Result<OpResult> {
        if let Some(why) = self.removes_data()
            && !d.st.removes_data.iter().any(|r| r == why)
        {
            d.st.removes_data.push(why.to_string());
        }
        if matches!(self, Op::EditText { .. } | Op::EditBlock { .. }) {
            d.st.text_changed = true;
        }
        if matches!(self, Op::ReplacePageImage { .. } | Op::RemovePageImage { .. } | Op::RemoveImage { .. }) {
            d.st.images_changed = true;
        }
        match self {
            Op::Rotate { pages, degrees, absolute } => super::pages::rotate(d, pages, *degrees, *absolute).map(|_| OpResult::None),
            Op::Crop { boxes } => super::pages::crop(d, boxes).map(OpResult::Boxes),
            Op::Uncrop { pages } => super::crop::uncrop(d, pages).map(|_| OpResult::None),
            Op::Resize { pages, size, fit } => super::crop::resize(d, pages, *size, *fit).map(|_| OpResult::None),
            Op::SetMetadata { changes, clear, strip_xmp } => super::pages::set_metadata(d, changes, *clear, *strip_xmp).map(|_| OpResult::None),
            Op::Stamp { items, spec } => super::stamp::stamp(d, items, spec).map(OpResult::Boxes),
            Op::InsertBlank { at, count, size } => super::blank::insert_blank(d, *at, *count, *size).map(|_| OpResult::None),
            Op::Draw { page, items } => super::draw::draw(d, *page, items).map(|_| OpResult::None),
            Op::AddText { page, item } => super::fonts::add_text(d, *page, item).map(|_| OpResult::None),
            Op::Redact { areas, images, fill, terms, remove_hidden } => super::redact::redact(d, areas, images, *fill, terms, *remove_hidden).map(OpResult::Redacted),
            Op::SetPages { picks, options } => {
                if picks.is_empty() {
                    return Err(reader_core::Error::new(reader_core::ErrorKind::InvalidArgument, "no pages selected"));
                }
                for p in picks {
                    let n = if p.source < d.sources.len() { d.source_pages(p.source).len() } else { 0 };
                    if p.page >= n {
                        return Err(reader_core::Error::page(p.page, n));
                    }
                }
                let mut picks = picks.clone();
                let mut seen = std::collections::HashSet::new();
                for p in &mut picks {
                    if !seen.insert((p.source, p.page)) {
                        p.page = super::pages::copy(d, p.source, p.page);
                    }
                }
                super::pages::widgets_to_first(d, &picks);
                d.st.pages = Some(picks);
                d.st.assemble = options.clone();
                Ok(OpResult::None)
            }
            Op::AddMarkup { page, markup, id, date } => super::annots::add(d, *page, markup, id, date).map(OpResult::Annot),
            Op::EditMarkup { page, annot, markup, date } => super::annots::edit(d, *page, *annot, markup, date).map(|_| OpResult::None),
            Op::DeleteAnnots { items } => super::annots::delete(d, items).map(|_| OpResult::None),
            Op::AddLink { page, spec } => super::links::add(d, *page, spec).map(OpResult::Annot),
            Op::AddSound { spec } => super::media_author::add_sound(d, spec).map(OpResult::Annot),
            Op::AddScreenMedia { spec } => super::media_author::add_screen_media(d, spec).map(OpResult::Annot),
            Op::EditLink { page, annot, spec } => super::links::edit(d, *page, *annot, spec).map(|_| OpResult::None),
            Op::DeleteLinks { items } => super::links::delete(d, items).map(|_| OpResult::None),
            Op::SetFields { values } => super::forms::set(d, values).map(|_| OpResult::None),
            Op::UpdateForm { changes, clear_need_appearances } => super::forms::update_form(d, changes, *clear_need_appearances).map(|_| OpResult::None),
            Op::StripScripts => super::forms::strip_scripts(d).map(|_| OpResult::None),
            Op::SetDocScript { name, code } => match code {
                Some(code) => super::script_author::set_doc_script(d, name, code).map(|_| OpResult::None),
                None => super::script_author::remove_doc_script(d, name).map(|_| OpResult::None),
            },
            Op::SetPageScript { page, event, code } => super::script_author::set_page_script(d, *page, *event, code.as_deref()).map(|_| OpResult::None),
            Op::SetFieldScript { field, event, code } => super::script_author::set_field_script(d, field, *event, code.as_deref()).map(|_| OpResult::None),
            Op::SetCalculationOrder { fields } => super::script_author::set_calculation_order(d, fields).map(|_| OpResult::None),
            Op::AddFields { specs } => super::form_author::add_fields(d, specs).map(OpResult::Refs),
            Op::EditField { name, patch } => super::form_author::edit_field(d, name, patch).map(|_| OpResult::None),
            Op::AddFieldWidget { name, page, rect, look, hidden } => super::form_author::add_widget(d, name, *page, *rect, look.as_ref(), *hidden).map(OpResult::Annot),
            Op::SetTabOrder { pages, order } => super::form_author::set_tab_order(d, pages, *order).map(|_| OpResult::None),
            Op::SetPageTransition { pages, transition } => super::transition::set_transitions(d, pages, transition.as_ref()).map(|_| OpResult::None),
            Op::SetPageDuration { pages, seconds } => super::transition::set_durations(d, pages, *seconds).map(|_| OpResult::None),
            Op::DeleteFields { names } => super::form_author::delete_fields(d, names).map(OpResult::Count),
            Op::FlattenForm { pages } => super::form_author::flatten(d, pages.as_deref()).map(OpResult::Count),
            Op::Flatten { forms, annotations, pages } => super::form_author::flatten_doc(d, *forms, *annotations, pages.as_deref()).map(|(f, a)| OpResult::Count(f + a)),
            Op::Impose { spec } => super::impose::impose(d, spec).map(OpResult::Count),
            Op::ExpandPages { pages, add, centre } => super::crop::expand_pages(d, pages, *add, *centre).map(|_| OpResult::None),
            Op::RemoveWatermarks { ids } => super::watermarks::remove_watermarks(d, ids).map(OpResult::Count),
            Op::HeaderFooter { spec } => super::stamp::header_footer(d, spec).map(OpResult::Count),
            Op::Greyscale { pages, include_markup } => super::greyscale::convert_to_greyscale(d, pages.as_deref(), *include_markup).map(|(_, p)| OpResult::Count(p)),
            Op::SetOutline { items } => super::outline::set(d, items).map(|_| OpResult::None),
            Op::AddLayer { spec } => super::layers::add_layer(d, spec).map(|_| OpResult::None),
            Op::EditLayer { layer, patch } => super::layers::edit_layer(d, layer, patch).map(|_| OpResult::None),
            Op::DeleteLayer { layer } => super::layers::delete_layer(d, layer).map(|_| OpResult::None),
            Op::SetLayerOrder { layers: order } => super::layers::set_order(d, order).map(|_| OpResult::None),
            Op::AssignContentLayer { page, layer } => {
                let ocg = super::layers::find_layer(d, layer)?;
                super::layers::assign_content_layer(d, *page, ocg).map(|_| OpResult::None)
            }
            Op::AddAttachment { spec } => super::attachments::add_attachment(d, spec).map(|_| OpResult::None),
            Op::RemoveAttachment { name } => super::attachments::remove_attachment(d, name).map(|_| OpResult::None),
            Op::SetDests { dests, replace } => super::catalog::set_dests(d, dests, *replace).map(|_| OpResult::None),
            Op::DeleteDests { names } => super::catalog::delete_dests(d, names).map(|_| OpResult::None),
            Op::SetPageLabels { ranges } => super::catalog::set_page_labels(d, ranges).map(|_| OpResult::None),
            Op::SetOpenAction { action } => super::catalog::set_open_action(d, action).map(|_| OpResult::None),
            Op::SetViewerSettings { settings } => super::catalog::set_viewer_settings(d, settings).map(|_| OpResult::None),
            Op::AddImage { page, rect, image, id, opts } => super::picture::add_with(d, *page, *rect, image, id, opts).map(|_| OpResult::None),
            Op::MoveImage { page, id, rect } => super::picture::set_rect(d, *page, id, *rect).map(|_| OpResult::None),
            Op::RemoveImage { page, id } => super::picture::remove(d, *page, id).map(|_| OpResult::None),
            Op::MovePageImage { page, index, rect } => super::page_images::change(d, *page, *index, super::page_images::Change::To(*rect)).map(|_| OpResult::None),
            Op::ReplacePageImage { page, index, image } => super::page_images::change(d, *page, *index, super::page_images::Change::Replace(image.clone())).map(|_| OpResult::None),
            Op::RemovePageImage { page, index } => super::page_images::change(d, *page, *index, super::page_images::Change::Remove).map(|_| OpResult::None),
            Op::PlacePdfPage { page, bytes, src_page, rect, opts } => super::artwork::place_pdf_page(d, *page, bytes.clone(), *src_page, *rect, opts).map(|_| OpResult::None),
            Op::PlaceSvg { page, bytes, rect, opts } => super::artwork::place_svg(d, *page, bytes, *rect, opts).map(|_| OpResult::None),
            Op::InsertImages { at, images } => super::images::insert(d, *at, images).map(|_| OpResult::None),
            Op::InsertScans { at, pages } => super::scan::insert(d, *at, pages).map(|_| OpResult::None),
            Op::AddTextLayer { page, words } => super::scan::add_text_layer(d, *page, words).map(|_| OpResult::None),
            Op::EditText { page, index, text, font } => match font {
                Some(face) => super::text::edit_in(d, *page, *index, text, face).map(OpResult::Text),
                None => super::text::edit(d, *page, *index, text).map(OpResult::Text),
            },
            Op::EditBlock { page, lines, text, grow } => super::text::edit_block(d, *page, lines, text, *grow).map(OpResult::Text),
            Op::CloseUp { page, lines, by, leading } => super::text::close_up(d, *page, lines, *by, *leading).map(|_| OpResult::None),
            Op::AddSignature { page, rect, sig, id, date } => super::sign::add(d, *page, *rect, sig, id, date).map(OpResult::Annot),
            Op::SetAnnotRect { page, annot, rect, date } => super::sign::set_rect(d, *page, *annot, *rect, date).map(|_| OpResult::None),
            Op::AddStamp { page, center, width, angle, look, author, id, date } => super::stamps::add(d, *page, *center, *width, *angle, look, author, id, date).map(OpResult::Annot),
            Op::TurnStamp { page, annot, angle, date } => super::stamps::turn(d, *page, *annot, *angle, date).map(|_| OpResult::None),
            Op::StampOpacity { page, annot, opacity, date } => super::stamps::set_opacity(d, *page, *annot, *opacity, date).map(|_| OpResult::None),
            Op::ReplaceImages(list) => {
                for r in list {
                    let old = d.get_dict(r.image).unwrap_or_default();
                    let mut nd = Dict::new();
                    nd.set("Type", Obj::name(b"XObject"));
                    nd.set("Subtype", Obj::name(b"Image"));
                    nd.set("Width", Obj::Int(r.width as i64));
                    nd.set("Height", Obj::Int(r.height as i64));
                    nd.set("ColorSpace", Obj::name(if r.gray { b"DeviceGray" } else { b"DeviceRGB" }));
                    nd.set("BitsPerComponent", Obj::Int(8));
                    nd.set("Filter", Obj::name(b"DCTDecode"));
                    for k in [b"SMask".as_slice(), b"Interpolate", b"OC", b"Metadata", b"Intent", b"StructParent", b"Name"] {
                        if let Some(v) = old.get(k) {
                            nd.set(k, v.clone());
                        }
                    }
                    if let Some(m @ Obj::Ref(_)) = old.get(b"Mask") {
                        nd.set("Mask", m.clone());
                    }
                    d.set(r.image, Obj::Stream(Box::new(StreamObj { dict: nd, data: r.data.clone() })));
                }
                Ok(OpResult::None)
            }
        }
    }
}
