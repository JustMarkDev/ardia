use crate::{AbsoluteLength, TextAlign, TextStyle, TextStyleRefinement, Window};
use refineable::Refineable;
use std::{cell::RefCell, rc::Rc};

const MAX_FONT_SIZE_CACHE: usize = 16;
const MAX_FULL_CACHE: usize = 32;

struct TextStyleCache {
    default_style: Rc<TextStyle>,
    font_size: Vec<(Rc<TextStyle>, AbsoluteLength, Rc<TextStyle>)>,
    font_size_cursor: usize,
    full: Vec<(Rc<TextStyle>, TextStyleRefinement, Rc<TextStyle>)>,
    full_cursor: usize,
}

impl Default for TextStyleCache {
    fn default() -> Self {
        Self {
            default_style: Rc::new(TextStyle::default()),
            font_size: Vec::with_capacity(MAX_FONT_SIZE_CACHE),
            font_size_cursor: 0,
            full: Vec::with_capacity(MAX_FULL_CACHE),
            full_cursor: 0,
        }
    }
}

impl TextStyleCache {
    fn resolve_font_size(&mut self, parent: &Rc<TextStyle>, size: AbsoluteLength) -> Rc<TextStyle> {
        for (p, s, resolved) in &self.font_size {
            if Rc::ptr_eq(p, parent) && *s == size {
                return resolved.clone();
            }
        }
        let mut next = (**parent).clone();
        next.font_size = size;
        let resolved = Rc::new(next);
        if self.font_size.len() < MAX_FONT_SIZE_CACHE {
            self.font_size
                .push((parent.clone(), size, resolved.clone()));
        } else {
            self.font_size[self.font_size_cursor] = (parent.clone(), size, resolved.clone());
            self.font_size_cursor = (self.font_size_cursor + 1) % MAX_FONT_SIZE_CACHE;
        }
        resolved
    }

    fn resolve_full(
        &mut self,
        parent: &Rc<TextStyle>,
        refinement: &TextStyleRefinement,
    ) -> Rc<TextStyle> {
        for (p, r, resolved) in &self.full {
            if Rc::ptr_eq(p, parent) && r == refinement {
                return resolved.clone();
            }
        }
        let mut next = (**parent).clone();
        next.refine(refinement);
        let resolved = Rc::new(next);
        if self.full.len() < MAX_FULL_CACHE {
            self.full
                .push((parent.clone(), refinement.clone(), resolved.clone()));
        } else {
            self.full[self.full_cursor] = (parent.clone(), refinement.clone(), resolved.clone());
            self.full_cursor = (self.full_cursor + 1) % MAX_FULL_CACHE;
        }
        resolved
    }
}

thread_local! {
    static TEXT_STYLE_CACHE: RefCell<TextStyleCache> = RefCell::new(TextStyleCache::default());
}

#[derive(Clone)]
enum TextStyleEntry {
    FontSize(AbsoluteLength),
    Full(TextStyleRefinement),
}

pub(crate) struct TextStyleStack {
    refinements: Vec<TextStyleEntry>,
    resolved: RefCell<Vec<Option<Rc<TextStyle>>>>,
}

impl Default for TextStyleStack {
    fn default() -> Self {
        Self {
            refinements: Vec::new(),
            resolved: RefCell::new(vec![None]),
        }
    }
}

impl Clone for TextStyleStack {
    fn clone(&self) -> Self {
        Self {
            refinements: self.refinements.clone(),
            resolved: self.resolved.clone(),
        }
    }

    fn clone_from(&mut self, source: &Self) {
        self.refinements.clone_from(&source.refinements);
        self.resolved
            .get_mut()
            .clone_from(&source.resolved.borrow());
    }
}

impl TextStyleStack {
    #[inline]
    pub(crate) fn push(&mut self, refinement: TextStyleRefinement) {
        self.refinements.push(TextStyleEntry::Full(refinement));
        self.resolved.get_mut().push(None);
    }

    #[inline]
    pub(crate) fn push_font_size(&mut self, font_size: AbsoluteLength) {
        self.refinements.push(TextStyleEntry::FontSize(font_size));
        self.resolved.get_mut().push(None);
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.refinements.len()
    }

    pub(crate) fn truncate(&mut self, depth: usize) {
        if self.refinements.len() > depth {
            self.refinements.truncate(depth);
            self.resolved.get_mut().truncate(depth + 1);
        }
    }

    #[inline]
    pub(crate) fn pop(&mut self) {
        if let Some(depth) = self.refinements.len().checked_sub(1) {
            self.refinements.truncate(depth);
            self.resolved.get_mut().truncate(depth + 1);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.refinements.clear();
        self.resolved.get_mut().truncate(1);
    }

    pub(crate) fn resolve(&self) -> Rc<TextStyle> {
        let mut resolved = self.resolved.borrow_mut();
        let depth = self.refinements.len();
        if let Some(style) = &resolved[depth] {
            return style.clone();
        }
        TEXT_STYLE_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            let (mut style, from) =
                match resolved[..depth].iter().rposition(|style| style.is_some()) {
                    Some(known) => (resolved[known].clone().unwrap(), known),
                    None => {
                        let base = cache.default_style.clone();
                        resolved[0] = Some(base.clone());
                        (base, 0)
                    }
                };
            for (offset, entry) in self.refinements[from..].iter().enumerate() {
                style = match entry {
                    TextStyleEntry::FontSize(size) => cache.resolve_font_size(&style, *size),
                    TextStyleEntry::Full(refinement) => cache.resolve_full(&style, refinement),
                };
                resolved[from + offset + 1] = Some(style.clone());
            }
            style
        })
    }
}

impl TextStyleStack {
    pub(crate) fn text_align(&self) -> TextAlign {
        let depth = self.refinements.len();
        if let Some(style) = &self.resolved.borrow()[depth] {
            return style.text_align;
        }
        self.refinements
            .iter()
            .rev()
            .find_map(|entry| match entry {
                TextStyleEntry::FontSize(_) => None,
                TextStyleEntry::Full(refinement) => refinement.text_align,
            })
            .unwrap_or_default()
    }
}

#[inline]
pub(crate) fn text_style(window: &Window) -> Rc<TextStyle> {
    window.text_style_stack.resolve()
}

pub(crate) struct TextPaintStyle {
    pub(crate) text_align: TextAlign,
}

#[inline]
pub(crate) fn text_paint_style(window: &Window) -> TextPaintStyle {
    TextPaintStyle {
        text_align: window.text_style_stack.text_align(),
    }
}
