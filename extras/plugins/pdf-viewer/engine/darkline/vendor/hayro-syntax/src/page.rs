//! Reading the pages of a PDF document.

use crate::content::{TypedIter, UntypedIter};
use crate::object::Array;
use crate::object::Dict;
use crate::object::Name;
use crate::object::Rect;
use crate::object::Stream;
use crate::object::array::ArrayIter;
use crate::object::dict::keys::*;
use crate::object::{MaybeRef, Object};
use crate::reader::ReaderContext;
use crate::object::ObjRef;
use crate::sync::{Arc, FxHashMap, FxHashSet, Mutex, MutexExt, OnceLock, Weak};
use crate::transform::Transform;
use crate::util::FloatExt;
use crate::xref::XRef;
use alloc::vec;
use alloc::vec::Vec;

/// Attributes that can be inherited.
#[derive(Debug, Clone)]
struct PagesContext<'a> {
    media_box: Option<Rect>,
    crop_box: Option<Rect>,
    rotate: Option<i32>,
    resources: Dict<'a>,
}

impl PagesContext<'_> {
    fn new() -> Self {
        Self {
            media_box: None,
            crop_box: None,
            rotate: None,
            resources: Dict::empty(),
        }
    }
}

/// A structure holding the pages of a PDF document.
pub struct Pages<'a> {
    xref: &'a XRef,
    ctx: ReaderContext<'a>,
    /// The root of a page tree whose `/Count` is trusted: pages are resolved on demand, by
    /// descending the tree along the kids' counts. `None` when the tree was walked up front.
    root: Option<Dict<'a>>,
    /// One slot per page (`/Count` of them), filled on first use.
    slots: Vec<OnceLock<Option<Page<'a>>>>,
    /// Every page, from walking the whole tree: up front for a tree whose counts can't be
    /// trusted, or later when a lookup found them contradicted.
    walked: OnceLock<Vec<Page<'a>>>,
    /// Page-tree nodes already read during lookups, by where their dictionary sits in the
    /// file's bytes (stable, and unique per object; direct and indirect alike).
    nodes: Mutex<FxHashMap<usize, Arc<Node<'a>>>>,
    /// Set by `settle`: from then on the pages keep their places.
    settled: OnceLock<()>,
}

/// A kid in a page-tree node: an indirect object, or an index into `Node::direct`.
#[derive(Clone, Copy)]
enum Kid {
    Ref(ObjRef),
    Direct(u32),
}

/// A page-tree node's kids, read once, so finding a page is a binary search per level.
struct Node<'a> {
    kids: Vec<Kid>,
    direct: Vec<Dict<'a>>,
    /// Pages up to and including each kid; empty when every kid is a page.
    ends: Vec<u32>,
}

/// More pages than this in `/Count` is not believed.
const MAX_LAZY_PAGES: usize = 1 << 24;
/// A deeper tree than this is treated as malformed.
const MAX_TREE_DEPTH: usize = 64;

impl<'a> Pages<'a> {
    /// Create a new `Pages` object. When the root's `/Count` agrees with its kids, no page is
    /// read until it is asked for (as PDFium and Poppler do); otherwise the whole tree is walked.
    pub(crate) fn new(
        pages_dict: &Dict<'a>,
        ctx: &ReaderContext<'a>,
        xref: &'a XRef,
    ) -> Option<Self> {
        if let Some(count) = trusted_count(pages_dict, ctx, xref) {
            return Some(Self {
                xref,
                ctx: ctx.clone(),
                root: Some(pages_dict.clone()),
                slots: (0..count).map(|_| OnceLock::new()).collect(),
                walked: OnceLock::new(),
                nodes: Mutex::new(FxHashMap::default()),
                settled: OnceLock::new(),
            });
        }

        let mut pages = vec![];
        let pages_ctx = PagesContext::new();
        resolve_pages(pages_dict, &mut pages, pages_ctx, ctx)?;
        // Walked because the counts couldn't be trusted (not merely a very large tree).
        if node_count(pages_dict) != Some(pages.len()) {
            xref.note_page_tree(false);
        }

        Some(Self::from_walk(pages, ctx, xref))
    }

    fn from_walk(pages: Vec<Page<'a>>, ctx: &ReaderContext<'a>, xref: &'a XRef) -> Self {
        let walked = OnceLock::new();
        let _ = walked.set(pages);
        Self { xref, ctx: ctx.clone(), root: None, slots: Vec::new(), walked, nodes: Mutex::new(FxHashMap::default()), settled: OnceLock::new() }
    }

    /// Create a new `Pages` object by bruteforce-searching.
    ///
    /// Of course this could result in the order of pages being messed up, but
    /// this is still better than nothing.
    pub(crate) fn new_brute_force(ctx: &ReaderContext<'a>, xref: &'a XRef) -> Option<Self> {
        let mut pages = vec![];

        for object in xref.objects() {
            if let Some(dict) = object.into_dict()
                && let Some(page) = Page::new(&dict, &PagesContext::new(), ctx, true)
            {
                pages.push(page);
            }
        }

        if pages.is_empty() {
            return None;
        }
        xref.note_page_tree(true);

        Some(Self::from_walk(pages, ctx, xref))
    }

    /// Return the xref table (of the document the pages belong to).   
    pub fn xref(&self) -> &'a XRef {
        self.xref
    }

    /// The number of pages. For a lazily read tree this is its `/Count`; it changes only if a
    /// later lookup finds the tree contradicting its counts (then the whole tree is walked).
    pub fn len(&self) -> usize {
        self.walked.get().map_or(self.slots.len(), Vec::len)
    }

    /// Whether the document has no pages.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The page at `index`, read on first use.
    pub fn get(&self, index: usize) -> Option<&Page<'a>> {
        if let Some(walked) = self.walked.get() {
            return walked.get(index);
        }
        let root = self.root.as_ref()?;
        let slot = self.slots.get(index)?;
        match slot.get_or_init(|| self.lookup(root, index)) {
            Some(page) => Some(page),
            // The tree contradicts its counts: walk it, as for an untrusted tree.
            None => self.walk().get(index),
        }
    }

    /// Patched: the pages keep their places from now on. Until then (while the document is
    /// opened, on one thread) a lookup that finds the tree contradicting its counts walks it, and
    /// the pages are the ones the walk finds; after, a page the counts lead nowhere for is a blank
    /// page in its place (as PDFium and MuPDF show it), the others where the counts put them. Read
    /// in parallel, whichever page found the contradiction first renumbered the pages the other
    /// threads had yet to read: issue22011.pdf's unreadable page 40 dropped out, the pages after
    /// it read as their neighbours, a different set each run.
    pub fn settle(&self) {
        let _ = self.settled.set(());
    }

    /// Page `index` by the kids' counts; once settled, a blank page where they lead nowhere.
    fn lookup(&self, root: &Dict<'a>, index: usize) -> Option<Page<'a>> {
        match self.descend(root, index) {
            Ok(page) => Some(page),
            Err(ctx) if self.settled.get().is_some() => Page::new(&Dict::empty(), &ctx, &self.ctx, false),
            Err(_) => None,
        }
    }

    /// Whether every page has been read (`iter` and `resolve_all` then cost nothing).
    pub fn is_resolved(&self) -> bool {
        self.walked.get().is_some() || self.slots.iter().all(|s| s.get().is_some())
    }

    /// Read every page by walking the tree once (cheaper than looking each page up).
    pub fn resolve_all(&self) {
        if self.is_resolved() {
            return;
        }
        let Some(root) = &self.root else { return };
        // The counts followed through the whole tree: the pages a lookup each would find. The
        // walk below may find others (it reads a page listed twice once: bug_1506.pdf's 4 pages
        // are 2), so it is no substitute for lookups made already, or to come once settled.
        let mut pages = vec![];
        if self.counted(root, PagesContext::new(), 0, &mut pages).is_some() && pages.len() == self.slots.len() {
            for (slot, page) in self.slots.iter().zip(pages) {
                let _ = slot.set(Some(page));
            }
            return;
        }
        if self.settled.get().is_some() {
            for i in 0..self.slots.len() {
                let _ = self.get(i);
            }
            return;
        }
        let mut pages = vec![];
        let _ = resolve_pages(root, &mut pages, PagesContext::new(), &self.ctx);
        if pages.len() == self.slots.len() {
            for (slot, page) in self.slots.iter().zip(pages) {
                let _ = slot.set(Some(page));
            }
        } else {
            self.xref.note_page_tree(false);
            let _ = self.walked.set(pages);
        }
    }

    /// Every page, in order (reads them all first).
    pub fn iter(&self) -> impl Iterator<Item = &Page<'a>> + '_ {
        self.resolve_all();
        (0..self.len()).filter_map(move |i| self.get(i))
    }

    fn walk(&self) -> &Vec<Page<'a>> {
        self.walked.get_or_init(|| {
            // Only a tree that contradicts its counts is walked here.
            self.xref.note_page_tree(false);
            let mut pages = vec![];
            if let Some(root) = &self.root {
                let _ = resolve_pages(root, &mut pages, PagesContext::new(), &self.ctx);
            }
            pages
        })
    }

    fn load_kid(&self, node: &Node<'a>, kid: Kid) -> Option<Dict<'a>> {
        match kid {
            Kid::Ref(id) => self.xref.get_with::<Dict<'a>>(id.into(), &self.ctx),
            Kid::Direct(i) => node.direct.get(i as usize).cloned(),
        }
    }

    /// A node's kids and their page counts, read on its first lookup. `None` when a kid's count
    /// is missing or the kids add up to more than the node's `/Count` allows.
    fn node(&self, dict: &Dict<'a>) -> Option<Arc<Node<'a>>> {
        let id = dict.data().as_ptr() as usize;
        if let Some(n) = self.nodes.get().get(&id) {
            return Some(n.clone());
        }
        let count = node_count(dict)?;
        let mut node = Node { kids: Vec::new(), direct: Vec::new(), ends: Vec::new() };
        for kid in dict.get::<Array<'a>>(KIDS)?.raw_iter() {
            let kid = match kid {
                MaybeRef::Ref(r) => Kid::Ref(r),
                MaybeRef::NotRef(o) => {
                    node.direct.push(o.into_dict().unwrap_or_default());
                    Kid::Direct(node.direct.len() as u32 - 1)
                }
            };
            node.kids.push(kid);
        }
        // As many kids as pages: every kid is a page (checked as each is read).
        if node.kids.len() != count {
            let mut end = 0u32;
            for &kid in &node.kids {
                // An unreadable kid holds no pages, as in the full walk.
                end += match self.load_kid(&node, kid) {
                    Some(d) if is_pages_node(&d) => u32::try_from(node_count(&d)?).ok()?,
                    Some(_) => 1,
                    None => 0,
                };
                node.ends.push(end);
            }
            if end as usize != count {
                return None;
            }
        }
        let node = Arc::new(node);
        self.nodes.get().insert(id, node.clone());
        Some(node)
    }

    /// Find page `index` by its kids' counts. When the tree contradicts them, the attributes
    /// inherited down to where it did.
    fn descend(&self, root: &Dict<'a>, mut index: usize) -> Result<Page<'a>, PagesContext<'a>> {
        let mut dict = root.clone();
        let mut ctx = PagesContext::new();
        for _ in 0..MAX_TREE_DEPTH {
            // Not `PageTreeFrame::new`: reading `/Kids` scans the whole array, which made each
            // lookup in a flat 50k-page tree cost 0.3 ms. The node holds the kids already.
            ctx = inherit(&dict, ctx);
            let Some(node) = self.node(&dict) else { return Err(ctx) };
            let (kid, before) = if node.ends.is_empty() {
                (node.kids.get(index).copied(), 0)
            } else {
                let j = node.ends.partition_point(|&e| e as usize <= index);
                (node.kids.get(j).copied(), if j == 0 { 0 } else { node.ends[j - 1] as usize })
            };
            let Some(kid) = kid.and_then(|k| self.load_kid(&node, k)) else { return Err(ctx) };
            index -= before;
            if !is_pages_node(&kid) {
                // A flat node's kid must be a page; any node's leaf is the page asked for.
                return Page::new(&kid, &ctx, &self.ctx, false).ok_or(ctx);
            }
            if node.ends.is_empty() {
                return Err(ctx);
            }
            dict = kid;
        }
        Err(ctx)
    }

    /// Every page under `dict`, in order, as `descend` finds each. `None` where the tree
    /// contradicts the counts (then each page is looked up on its own).
    fn counted(&self, dict: &Dict<'a>, ctx: PagesContext<'a>, depth: usize, out: &mut Vec<Page<'a>>) -> Option<()> {
        if depth == MAX_TREE_DEPTH {
            return None;
        }
        let ctx = inherit(dict, ctx);
        let node = self.node(dict)?;
        for &kid in &node.kids {
            match self.load_kid(&node, kid) {
                Some(kid) if !is_pages_node(&kid) => out.push(Page::new(&kid, &ctx, &self.ctx, false)?),
                // In a flat node every kid is a page.
                _ if node.ends.is_empty() => return None,
                Some(kid) => self.counted(&kid, ctx.clone(), depth + 1, out)?,
                // An unreadable kid holds no pages, as `node` counts it.
                None => {}
            }
        }
        Some(())
    }
}

impl<'a> core::ops::Index<usize> for Pages<'a> {
    type Output = Page<'a>;

    fn index(&self, index: usize) -> &Self::Output {
        self.get(index).expect("page index out of range")
    }
}

/// The attributes a page-tree node passes down to its pages.
fn inherit<'a>(dict: &Dict<'a>, mut ctx: PagesContext<'a>) -> PagesContext<'a> {
    ctx.media_box = dict.get::<Rect>(MEDIA_BOX).or(ctx.media_box);
    ctx.crop_box = dict.get::<Rect>(CROP_BOX).or(ctx.crop_box);
    ctx.rotate = dict.get::<i32>(ROTATE).or(ctx.rotate);
    if let Some(resources) = dict.get::<Dict<'a>>(RESOURCES) {
        ctx.resources = resources;
    }
    ctx
}

fn is_pages_node(dict: &Dict<'_>) -> bool {
    dict.get::<Name<'_>>(TYPE).as_deref() == Some(PAGES)
}

fn node_count(dict: &Dict<'_>) -> Option<usize> {
    usize::try_from(dict.get::<i64>(COUNT)?).ok()
}

/// The root's `/Count`, when it is believable and its kids' counts add up to it.
fn trusted_count<'a>(root: &Dict<'a>, ctx: &ReaderContext<'a>, xref: &'a XRef) -> Option<usize> {
    let count = node_count(root)?;
    if count == 0 || count > MAX_LAZY_PAGES || count > xref.len() {
        return None;
    }
    let kids = root.get::<Array<'a>>(KIDS)?;
    // A flat tree (every kid a page) is checked page by page as it is read.
    if kids.raw_iter().count() == count {
        return Some(count);
    }
    let mut n_kids = 0;
    let mut sum = 0usize;
    for kid in kids.raw_iter() {
        n_kids += 1;
        if n_kids > count {
            return None;
        }
        let dict = match kid {
            MaybeRef::Ref(id) => xref.get_with::<Dict<'a>>(id.into(), ctx),
            MaybeRef::NotRef(object) => object.into_dict(),
        };
        sum += match &dict {
            Some(d) if is_pages_node(d) => node_count(d)?,
            Some(_) => 1,
            None => 0,
        };
    }
    (sum == count).then_some(count)
}

struct PageTreeFrame<'a> {
    kids: ArrayIter<'a>,
    ctx: PagesContext<'a>,
}

impl<'a> PageTreeFrame<'a> {
    fn new(dict: &Dict<'a>, mut ctx: PagesContext<'a>) -> Option<Self> {
        ctx.media_box = dict.get::<Rect>(MEDIA_BOX).or(ctx.media_box);
        ctx.crop_box = dict.get::<Rect>(CROP_BOX).or(ctx.crop_box);
        ctx.rotate = dict.get::<i32>(ROTATE).or(ctx.rotate);
        if let Some(resources) = dict.get::<Dict<'a>>(RESOURCES) {
            ctx.resources = resources;
        }

        Some(Self {
            kids: dict.get::<Array<'a>>(KIDS)?.raw_iter(),
            ctx,
        })
    }
}

fn resolve_pages<'a>(
    pages_dict: &Dict<'a>,
    entries: &mut Vec<Page<'a>>,
    ctx: PagesContext<'a>,
    reader_ctx: &ReaderContext<'a>,
) -> Option<()> {
    let mut visited = FxHashSet::default();

    if let Some(id) = pages_dict.obj_id() {
        visited.insert(id);
    }

    let mut stack = vec![PageTreeFrame::new(pages_dict, ctx)?];

    while let Some(frame) = stack.last_mut() {
        let Some(kid) = frame.kids.next() else {
            stack.pop();

            continue;
        };

        let dict = match kid {
            MaybeRef::Ref(id) => {
                if !visited.insert(id.into()) {
                    continue;
                }

                reader_ctx
                    .xref()
                    .get_with::<Dict<'a>>(id.into(), reader_ctx)
            }
            MaybeRef::NotRef(object) => object.into_dict(),
        };

        let Some(dict) = dict else {
            continue;
        };

        match dict.get::<Name<'_>>(TYPE).as_deref() {
            Some(PAGES) => {
                if let Some(child) = PageTreeFrame::new(&dict, frame.ctx.clone()) {
                    stack.push(child);
                }
            }
            // Let's be lenient and assume it's a `Page` in case it's `None` or something else
            // (see corpus test case 0083781).
            _ => {
                if let Some(page) = Page::new(&dict, &frame.ctx, reader_ctx, false) {
                    entries.push(page);
                }
            }
        }
    }

    Some(())
}

/// The rotation of the page.
#[derive(Debug, Copy, Clone)]
pub enum Rotation {
    /// No rotation.
    None,
    /// A rotation of 90 degrees.
    Horizontal,
    /// A rotation of 180 degrees.
    Flipped,
    /// A rotation of 270 degrees.
    FlippedHorizontal,
}

/// A PDF page.
pub struct Page<'a> {
    inner: Dict<'a>,
    media_box: Rect,
    crop_box: Rect,
    rotation: Rotation,
    page_streams: OnceLock<Option<Arc<Vec<u8>>>>,
    /// Patched: the decoded content stream, shared by the page and its detached copies while
    /// one of them holds it.
    shared: Arc<Mutex<Weak<Vec<u8>>>>,
    resources: Resources<'a>,
    ctx: ReaderContext<'a>,
}

impl<'a> Page<'a> {
    fn new(
        dict: &Dict<'a>,
        ctx: &PagesContext<'a>,
        reader_ctx: &ReaderContext<'a>,
        brute_force: bool,
    ) -> Option<Self> {
        // In general, pages without content are allowed, but in case we are brute-forcing
        // we ignore them.
        if brute_force && !dict.contains_key(CONTENTS) {
            return None;
        }

        let media_box = dict.get::<Rect>(MEDIA_BOX).or(ctx.media_box).unwrap_or(LETTER);

        let crop_box = dict
            .get::<Rect>(CROP_BOX)
            .or(ctx.crop_box)
            .unwrap_or(media_box);

        let rotation = match dict
            .get::<i32>(ROTATE)
            .or(ctx.rotate)
            .unwrap_or(0)
            .rem_euclid(360)
        {
            0 => Rotation::None,
            90 => Rotation::Horizontal,
            180 => Rotation::Flipped,
            270 => Rotation::FlippedHorizontal,
            _ => Rotation::None,
        };

        let resources = Resources::new(
            dict.get::<Dict<'a>>(RESOURCES)
                .unwrap_or_else(|| ctx.resources.clone()),
        );

        Some(Self {
            inner: dict.clone(),
            media_box,
            crop_box,
            rotation,
            page_streams: OnceLock::new(),
            shared: Arc::new(Mutex::new(Weak::new())),
            resources,
            ctx: reader_ctx.clone(),
        })
    }

    /// Patched: a copy of the page that doesn't keep the page's cached content stream, so
    /// whole-document passes don't hold every page's decoded content. Copies alive at the same
    /// time (one per rendering thread) share one decoded stream.
    pub fn detached(&self) -> Page<'a> {
        Page {
            inner: self.inner.clone(),
            media_box: self.media_box,
            crop_box: self.crop_box,
            rotation: self.rotation,
            page_streams: OnceLock::new(),
            shared: self.shared.clone(),
            resources: self.resources.clone(),
            ctx: self.ctx.clone(),
        }
    }

    fn operations_impl(&self) -> Option<UntypedIter<'_>> {
        let stream = self.page_stream()?;
        let iter = UntypedIter::new(stream);

        Some(iter)
    }

    /// Return the decoded content stream of the page.
    pub fn page_stream(&self) -> Option<&[u8]> {
        self.page_streams
            .get_or_init(|| {
                // Patched: decoded once while a copy holds it (the others wait for it).
                let mut shared = self.shared.get();
                if let Some(data) = shared.upgrade() {
                    return Some(data);
                }
                let data = Arc::new(self.decode_contents()?);
                *shared = Arc::downgrade(&data);
                Some(data)
            })
            .as_deref()
            .map(|d| d.as_slice())
    }

    fn decode_contents(&self) -> Option<Vec<u8>> {
        let convert_single = |s: Stream<'_>| {
            let data = s.decoded_data().ok()?;
            Some(data.into_owned())
        };

        if let Some(stream) = self.inner.get::<Stream<'_>>(CONTENTS) {
            convert_single(stream)
        } else if let Some(array) = self.inner.get::<Array<'_>>(CONTENTS) {
            let streams: Vec<_> = array
                .raw_iter()
                .filter_map(|item| item.resolve(&self.ctx)?.into_stream())
                .filter_map(convert_single)
                .collect();

            // Patched: one buffer of the final size (growing one left a copy per doubling).
            let mut collected = Vec::with_capacity(streams.iter().map(|s| s.len() + 1).sum());

            for stream in streams {
                collected.extend_from_slice(&stream);
                // Streams must have at least one whitespace in-between.
                collected.push(b' ');
            }

            Some(collected)
        } else {
            None
        }
    }

    /// Get the resources of the page.
    pub fn resources(&self) -> &Resources<'a> {
        &self.resources
    }

    /// Get the media box of the page.
    pub fn media_box(&self) -> Rect {
        self.media_box
    }

    /// Get the rotation of the page.
    pub fn rotation(&self) -> Rotation {
        self.rotation
    }

    /// Get the crop box of the page.
    pub fn crop_box(&self) -> Rect {
        self.crop_box
    }

    /// Return the intersection of crop box and media box.
    pub fn intersected_crop_box(&self) -> Rect {
        self.crop_box().intersect(self.media_box())
    }

    /// Return the base dimensions of the page (same as `intersected_crop_box`, but with special
    /// handling applied for zero-area pages: US Letter, as for a missing media box).
    pub fn base_dimensions(&self) -> (f32, f32) {
        let crop_box = self.intersected_crop_box();

        if (crop_box.width() as f32).is_nearly_zero() || (crop_box.height() as f32).is_nearly_zero()
        {
            (LETTER.width() as f32, LETTER.height() as f32)
        } else {
            (
                crop_box.width().max(1.0) as f32,
                crop_box.height().max(1.0) as f32,
            )
        }
    }

    /// Return the with and height of the page that should be assumed when rendering the page.
    ///
    /// Depending on the document, it is either based on the media box or the crop box
    /// of the page. In addition to that, it also takes the rotation of the page into account.
    pub fn render_dimensions(&self) -> (f32, f32) {
        let (mut base_width, mut base_height) = self.base_dimensions();

        if matches!(
            self.rotation(),
            Rotation::Horizontal | Rotation::FlippedHorizontal
        ) {
            core::mem::swap(&mut base_width, &mut base_height);
        }

        (base_width, base_height)
    }

    /// Return an untyped iterator over the operators of the page's content stream.
    pub fn operations(&self) -> UntypedIter<'_> {
        self.operations_impl().unwrap_or(UntypedIter::empty())
    }

    /// Get the raw dictionary of the page.
    pub fn raw(&self) -> &Dict<'a> {
        &self.inner
    }

    /// Get the xref table (of the document the page belongs to).
    pub fn xref(&self) -> &'a XRef {
        self.ctx.xref()
    }

    /// Return a typed iterator over the operators of the page's content stream.
    pub fn typed_operations(&self) -> TypedIter<'_> {
        TypedIter::from_untyped(self.operations())
    }

    /// Return the initial transform that should be applied when rendering.
    ///
    /// This accounts for the mismatch between PDF's y-up and most renderers'
    /// y-down coordinate system, the rotation of the page and the offset of
    /// the crop box.
    pub fn initial_transform(&self, invert_y: bool) -> Transform {
        let crop_box = self.intersected_crop_box();
        let (_, base_height) = self.base_dimensions();
        let (width, height) = self.render_dimensions();

        let horizontal_t = Transform::ROTATE_CW_90 * Transform::translate((0.0, -width as f64));
        let flipped_horizontal_t =
            Transform::translate((0.0, height as f64)) * Transform::ROTATE_CCW_90;

        let rotation_transform = match self.rotation() {
            Rotation::None => Transform::IDENTITY,
            Rotation::Horizontal => {
                if invert_y {
                    horizontal_t
                } else {
                    flipped_horizontal_t
                }
            }
            Rotation::Flipped => {
                Transform::scale(-1.0) * Transform::translate((-width as f64, -height as f64))
            }
            Rotation::FlippedHorizontal => {
                if invert_y {
                    flipped_horizontal_t
                } else {
                    horizontal_t
                }
            }
        };

        let inversion_transform = if invert_y {
            Transform::new([1.0, 0.0, 0.0, -1.0, 0.0, base_height as f64])
        } else {
            Transform::IDENTITY
        };

        rotation_transform
            * inversion_transform
            * Transform::translate((-crop_box.x0, -crop_box.y0))
    }
}

/// A structure keeping track of the resources of a page.
#[derive(Clone, Debug)]
pub struct Resources<'a> {
    /// The raw dictionary of external graphics states.
    pub ext_g_states: Dict<'a>,
    /// The raw dictionary of fonts.
    pub fonts: Dict<'a>,
    /// The raw dictionary of properties.
    pub properties: Dict<'a>,
    /// The raw dictionary of color spaces.
    pub color_spaces: Dict<'a>,
    /// The raw dictionary of x objects.
    pub x_objects: Dict<'a>,
    /// The raw dictionary of patterns.
    pub patterns: Dict<'a>,
    /// The raw dictionary of shadings.
    pub shadings: Dict<'a>,
}

impl<'a> Resources<'a> {
    /// Create a new `Resources` object.
    pub fn new(resources: Dict<'a>) -> Self {
        let ext_g_states = resources.get::<Dict<'_>>(EXT_G_STATE).unwrap_or_default();
        let fonts = resources.get::<Dict<'_>>(FONT).unwrap_or_default();
        let color_spaces = resources.get::<Dict<'_>>(COLORSPACE).unwrap_or_default();
        let x_objects = resources.get::<Dict<'_>>(XOBJECT).unwrap_or_default();
        let patterns = resources.get::<Dict<'_>>(PATTERN).unwrap_or_default();
        let shadings = resources.get::<Dict<'_>>(SHADING).unwrap_or_default();
        let properties = resources.get::<Dict<'_>>(PROPERTIES).unwrap_or_default();

        Self {
            ext_g_states,
            fonts,
            color_spaces,
            properties,
            x_objects,
            patterns,
            shadings,
        }
    }

    /// Get an external graphics state by name.
    pub fn get_ext_g_state(&self, name: &Name<'_>) -> Option<Dict<'a>> {
        self.ext_g_states.get(name)
    }

    /// Get a color space by name.
    pub fn get_color_space(&self, name: &Name<'_>) -> Option<Object<'a>> {
        self.color_spaces.get(name)
    }

    /// Get a font by name.
    pub fn get_font(&self, name: &Name<'_>) -> Option<Dict<'a>> {
        self.fonts.get(name)
    }

    /// Get a pattern by name.
    pub fn get_pattern(&self, name: &Name<'_>) -> Option<Object<'a>> {
        self.patterns.get(name)
    }

    /// Get an x object by name.
    pub fn get_x_object(&self, name: &Name<'_>) -> Option<Stream<'a>> {
        self.x_objects.get(name)
    }

    /// Get a shading by name.
    pub fn get_shading(&self, name: &Name<'_>) -> Option<Object<'a>> {
        self.shadings.get(name)
    }
}

// <https://github.com/apache/pdfbox/blob/a53a70db16ea3133994120bcf1e216b9e760c05b/pdfbox/src/main/java/org/apache/pdfbox/pdmodel/common/PDRectangle.java#L38>
const POINTS_PER_INCH: f64 = 72.0;
const POINTS_PER_MM: f64 = 1.0 / (10.0 * 2.54) * POINTS_PER_INCH;

/// The dimension of an A4 page.
pub const A4: Rect = Rect {
    x0: 0.0,
    y0: 0.0,
    x1: 210.0 * POINTS_PER_MM,
    y1: 297.0 * POINTS_PER_MM,
};

/// The dimension of a US Letter page: what a page without a usable media box gets, as in
/// PDFium, pdf.js and Poppler.
pub const LETTER: Rect = Rect {
    x0: 0.0,
    y0: 0.0,
    x1: 8.5 * POINTS_PER_INCH,
    y1: 11.0 * POINTS_PER_INCH,
};

pub(crate) mod cached {
    use crate::page::Pages;
    use crate::reader::ReaderContext;
    use crate::xref::XRef;
    use core::ops::Deref;

    // Keep in sync with the implementation in `sync`. We duplicate it here
    // to make it more visible since we have unsafe code here.
    #[cfg(feature = "std")]
    pub(crate) use std::sync::Arc;

    #[cfg(not(feature = "std"))]
    pub(crate) use alloc::rc::Rc as Arc;

    pub(crate) struct CachedPages {
        pages: Pages<'static>,
        // NOTE: `pages` references the data in `xref`, so it's important that `xref`
        // appears after `pages` in the struct definition to ensure correct drop order.
        _xref: Arc<XRef>,
    }

    impl CachedPages {
        pub(crate) fn new(xref: Arc<XRef>) -> Option<Self> {
            // SAFETY:
            // - The XRef's location is stable in memory:
            //   - We wrapped it in a `Arc` (or `Rc` in `no_std`), which implements `StableDeref`.
            //   - The struct owns the `Arc`, ensuring that the inner value is not dropped during the whole
            //     duration.
            // - The internal 'static lifetime is not leaked because its rewritten
            //   to the self-lifetime in `pages()`.
            let xref_reference: &'static XRef = unsafe { core::mem::transmute(xref.deref()) };

            let ctx = ReaderContext::new(xref_reference, false);
            let pages = xref_reference
                .get_with(xref.trailer_data().pages_ref, &ctx)
                .and_then(|p| Pages::new(&p, &ctx, xref_reference))
                .or_else(|| Pages::new_brute_force(&ctx, xref_reference))?;

            Some(Self { pages, _xref: xref })
        }

        pub(crate) fn get(&self) -> &Pages<'_> {
            // SAFETY: as in `new`: the 'static stands for the borrow of `_xref`, which lives
            // as long as `self`. `Pages` is invariant in its lifetime (its pages sit in
            // `OnceLock`s), so shortening it needs this cast rather than plain subtyping.
            unsafe { core::mem::transmute::<&Pages<'static>, &Pages<'_>>(&self.pages) }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::pdf::Pdf;

    /// A one-page PDF (Catalog 1, Pages 2, Page 3) whose page dictionary has `page` added.
    pub(crate) fn one_page(page: &str) -> Vec<u8> {
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!("<< /Type /Page /Parent 2 0 R {page} >>"),
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = vec![];
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF", objs.len() + 1).as_bytes());
        out
    }

    #[test]
    fn missing_media_box_is_letter() {
        let pdf = Pdf::new(one_page("")).unwrap();
        assert_eq!(pdf.pages()[0].render_dimensions(), (612.0, 792.0));
    }

    #[test]
    fn zero_area_media_box_is_letter() {
        let pdf = Pdf::new(one_page("/MediaBox [0 0 0 0]")).unwrap();
        assert_eq!(pdf.pages()[0].render_dimensions(), (612.0, 792.0));
        let pdf = Pdf::new(one_page("/MediaBox [0 0 200 300]")).unwrap();
        assert_eq!(pdf.pages()[0].render_dimensions(), (200.0, 300.0));
    }
}
