use hayro_syntax::object::dict::keys::{
    AS, BASE_STATE, D, OCGS, OCMD, OCPROPERTIES, OFF, ON, P, TYPE,
};
use hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier};
use rustc_hash::FxHashSet;
use std::sync::{Arc, OnceLock};

/// The set of optional content groups that are switched off, as one resolved layer state.
///
/// A renderer that has already resolved the document's layers passes one of these in
/// [`InterpreterSettings::ocg_visibility`](crate::InterpreterSettings::ocg_visibility), so the
/// interpreter never reads the catalog's `/OCProperties` again. The
/// [`fingerprint`](Self::fingerprint) tells caches whether two states are the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OcgVisibility {
    inactive: FxHashSet<ObjectIdentifier>,
    fingerprint: u64,
}

impl OcgVisibility {
    /// A visibility state in which every optional content group is on.
    ///
    /// The empty state is created once and shared.
    pub fn all_visible() -> Arc<Self> {
        static ALL_VISIBLE: OnceLock<Arc<OcgVisibility>> = OnceLock::new();

        ALL_VISIBLE
            .get_or_init(|| {
                Arc::new(Self {
                    inactive: FxHashSet::default(),
                    fingerprint: 0,
                })
            })
            .clone()
    }

    /// Create a visibility state from the groups that are off.
    ///
    /// The order of the iterator doesn't matter: the groups are sorted before the
    /// [`fingerprint`](Self::fingerprint) is computed, so two states of the same set get the
    /// same fingerprint.
    pub fn from_inactive(inactive: impl IntoIterator<Item = ObjectIdentifier>) -> Self {
        let mut ids = inactive.into_iter().collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();

        let fingerprint = if ids.is_empty() {
            0
        } else {
            // FNV-1a, 64-bit, over each identifier's object and generation number in a fixed
            // byte order: a cache key that doesn't depend on the platform or the hash seed.
            let mut hash = 0xcbf2_9ce4_8422_2325u64;
            for id in &ids {
                for byte in id
                    .obj_number
                    .to_le_bytes()
                    .into_iter()
                    .chain(id.gen_number.to_le_bytes())
                {
                    hash ^= u64::from(byte);
                    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
                }
            }

            // Zero means "nothing is off", which is only true for an empty set.
            if hash == 0 { 1 } else { hash }
        };

        Self {
            inactive: ids.into_iter().collect(),
            fingerprint,
        }
    }

    /// The fingerprint of this state, for cache keys. `0` means every group is on.
    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    /// Whether the optional content group `id` is on.
    pub fn is_active(&self, id: ObjectIdentifier) -> bool {
        self.fingerprint == 0 || !self.inactive.contains(&id)
    }

    /// Whether every optional content group is on.
    pub fn is_all_visible(&self) -> bool {
        self.fingerprint == 0
    }

    /// Whether the optional content described by `props` is shown.
    ///
    /// `props` is an optional content group dictionary (with `ref_id` its reference), or an
    /// optional content membership dictionary, in which case its `/OCGs`, `/P` and `/VE` decide.
    /// The same test the interpreter applies to marked content and annotations, so a viewer can
    /// ask it about a link or an annotation's `/OC` without drawing anything.
    pub fn evaluate_oc_dict(&self, props: &Dict<'_>, ref_id: Option<ObjectIdentifier>) -> bool {
        evaluate_oc_dict_with(&|id| self.is_active(id), props, ref_id)
    }
}

/// Whether a property dictionary is an optional content membership dictionary (`/OCMD`).
///
/// `/Type` is optional in an inline dictionary, so `/OCGs` or `/VE` also identify one.
pub(crate) fn is_ocmd_dict(props: &Dict<'_>) -> bool {
    props.get::<Name<'_>>(TYPE).as_deref() == Some(OCMD)
        || props.contains_key(OCGS)
        || props.contains_key(b"VE")
}

pub(crate) enum InactiveSet {
    Shared(Arc<OcgVisibility>),
    Owned(FxHashSet<ObjectIdentifier>),
}

pub(crate) struct OcgState {
    inactive: InactiveSet,
    visibility_stack: Vec<bool>,
    /// Marked-content frames below this index belong to an enclosing scope.
    base_depth: usize,
}

impl OcgState {
    fn dummy() -> Self {
        Self {
            inactive: InactiveSet::Owned(FxHashSet::default()),
            visibility_stack: vec![],
            base_depth: 0,
        }
    }

    /// Use a visibility state that was resolved elsewhere: no catalog lookup and no set copy.
    pub(crate) fn from_visibility(visibility: Arc<OcgVisibility>) -> Self {
        Self {
            inactive: InactiveSet::Shared(visibility),
            visibility_stack: vec![],
            base_depth: 0,
        }
    }

    pub(crate) fn from_catalog(catalog: &Dict<'_>) -> Self {
        let Some(oc_properties) = catalog.get::<Dict<'_>>(OCPROPERTIES) else {
            return Self::dummy();
        };

        // `/D` is one configuration dictionary, but some writers put it in an array with the
        // default configuration first.
        let config = oc_properties.get::<Dict<'_>>(D).or_else(|| {
            oc_properties
                .get::<Array<'_>>(D)
                .and_then(|configs| configs.iter::<Dict<'_>>().next())
        });

        let Some(config) = config else {
            return Self::dummy();
        };

        let mut inactive = FxHashSet::default();

        let base_state = config
            .get::<Name<'_>>(BASE_STATE)
            .and_then(|b| BaseState::from_name(b.as_ref()));

        if base_state.unwrap_or(BaseState::On) == BaseState::Off
            && let Some(ocgs) = oc_properties.get::<Array<'_>>(OCGS)
        {
            for item in ocgs.raw_iter() {
                if let Some(ref_) = item.as_obj_ref() {
                    let id: ObjectIdentifier = ref_.into();
                    inactive.insert(id);
                }
            }
        }

        {
            let mut read_ocg_array = |key, insert_active: bool| {
                if let Some(arr) = config.get::<Array<'_>>(key) {
                    for item in arr.raw_iter() {
                        if let Some(ref_) = item.as_obj_ref() {
                            let id: ObjectIdentifier = ref_.into();
                            if insert_active {
                                inactive.remove(&id);
                            } else {
                                inactive.insert(id);
                            }
                        }
                    }
                }
            };

            read_ocg_array(ON, true);
            read_ocg_array(OFF, false);
        }

        apply_view_usage(&config, &mut inactive);

        Self {
            inactive: InactiveSet::Owned(inactive),
            visibility_stack: Vec::new(),
            base_depth: 0,
        }
    }

    fn is_ocg_active(&self, id: ObjectIdentifier) -> bool {
        match &self.inactive {
            InactiveSet::Shared(visibility) => visibility.is_active(id),
            InactiveSet::Owned(inactive) => !inactive.contains(&id),
        }
    }

    pub(crate) fn begin_single_oc(&mut self, ocg_id: ObjectIdentifier) {
        let is_active = self.is_ocg_active(ocg_id);
        let visible = self.is_visible() && is_active;
        self.visibility_stack.push(visible);
    }

    pub(crate) fn begin_ocmd(&mut self, ocmd: &Dict<'_>) {
        let visible = self.is_visible() && eval_ocmd(ocmd, &|id| self.is_ocg_active(id));
        self.visibility_stack.push(visible);
    }

    /// Whether an annotation's `/OC` is visible without entering it: the same test as marked
    /// content's `BDC`, for content that isn't drawn through a marked-content operator.
    pub(crate) fn oc_visible(&self, props: &Dict<'_>, ref_id: Option<ObjectIdentifier>) -> bool {
        self.is_visible() && evaluate_oc_dict_with(&|id| self.is_ocg_active(id), props, ref_id)
    }

    pub(crate) fn begin_marked_content(&mut self) {
        let visible = self.is_visible();
        self.visibility_stack.push(visible);
    }

    pub(crate) fn end_marked_content(&mut self) {
        // A stray `EMC` can't pop a frame that belongs to the caller: a form XObject's `/OC`
        // frame, or an outer stream's.
        if self.visibility_stack.len() > self.base_depth {
            self.visibility_stack.pop();
        }
    }

    /// Start a scope whose marked-content frames can't be popped from inside it.
    ///
    /// Returns the previous base depth, to be passed to [`Self::pop_scope`].
    pub(crate) fn push_scope(&mut self) -> usize {
        let previous = self.base_depth;
        self.base_depth = self.visibility_stack.len();
        previous
    }

    /// End a scope: drop the frames it left open and restore the enclosing base depth.
    pub(crate) fn pop_scope(&mut self, previous_base: usize) {
        self.visibility_stack.truncate(self.base_depth);
        self.base_depth = previous_base;
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.visibility_stack.last().copied().unwrap_or(true)
    }
}

impl Default for OcgState {
    fn default() -> Self {
        Self::dummy()
    }
}

/// The visibility test shared by [`OcgVisibility`] and [`OcgState`].
fn evaluate_oc_dict_with(
    is_ocg_active: &dyn Fn(ObjectIdentifier) -> bool,
    props: &Dict<'_>,
    ref_id: Option<ObjectIdentifier>,
) -> bool {
    if is_ocmd_dict(props) {
        eval_ocmd(props, is_ocg_active)
    } else {
        ref_id.is_none_or(is_ocg_active)
    }
}

/// Apply the `/D /AS` usage applications for the `/View` event and category.
fn apply_view_usage(config: &Dict<'_>, inactive: &mut FxHashSet<ObjectIdentifier>) {
    let Some(applications) = config.get::<Array<'_>>(AS) else {
        return;
    };

    for application in applications.iter::<Dict<'_>>() {
        let is_view_event = application
            .get::<Name<'_>>(b"Event")
            .is_some_and(|event| event.as_ref() == b"View");
        if !is_view_event {
            continue;
        }

        let mentions_view = application
            .get::<Array<'_>>(b"Category")
            .is_some_and(|categories| {
                categories
                    .iter::<Name<'_>>()
                    .any(|category| category.as_ref() == b"View")
            });
        if !mentions_view {
            continue;
        }

        let Some(ocgs) = application.get::<Array<'_>>(OCGS) else {
            continue;
        };

        let mut resolved = ocgs.flex_iter();
        for item in ocgs.raw_iter() {
            // Read as `Object` so non-dictionary entries still advance `resolved` in lockstep
            // with `raw_iter`.
            let ocg = resolved.next::<Object<'_>>();
            let Some(ref_) = item.as_obj_ref() else {
                continue;
            };
            let Some(Object::Dict(ocg)) = ocg else {
                continue;
            };

            let view_state = ocg
                .get::<Dict<'_>>(b"Usage")
                .and_then(|usage| usage.get::<Dict<'_>>(b"View"))
                .and_then(|view| view.get::<Name<'_>>(b"ViewState"));

            match view_state.as_deref() {
                Some(b"ON") => {
                    inactive.remove(&ref_.into());
                }
                Some(b"OFF") => {
                    inactive.insert(ref_.into());
                }
                _ => {}
            }
        }
    }
}

/// Whether an optional content membership dictionary is active.
fn eval_ocmd(ocmd: &Dict<'_>, is_ocg_active: &dyn Fn(ObjectIdentifier) -> bool) -> bool {
    // A visibility expression decides on its own; `/OCGs` and `/P` are then ignored.
    if let Some(ve) = ocmd.get::<Array<'_>>(b"VE") {
        let mut budget = 256u32;
        return eval_ve(&ve, 0, &mut budget, is_ocg_active);
    }

    let policy = ocmd
        .get::<Name<'_>>(P)
        .and_then(|n| OcmdPolicy::from_name(n.as_ref()))
        .unwrap_or(OcmdPolicy::AnyOn);

    if let Some(ocgs) = ocmd.get::<Array<'_>>(OCGS) {
        return match policy {
            OcmdPolicy::AllOn => {
                for item in ocgs.raw_iter() {
                    if let Some(ref_) = item.as_obj_ref()
                        && !is_ocg_active(ref_.into())
                    {
                        return false;
                    }
                }
                true
            }
            OcmdPolicy::AnyOn => {
                let mut any = false;
                for item in ocgs.raw_iter() {
                    if let Some(ref_) = item.as_obj_ref() {
                        any = true;
                        if is_ocg_active(ref_.into()) {
                            return true;
                        }
                    }
                }
                !any
            }
            OcmdPolicy::AnyOff => {
                let mut any = false;
                for item in ocgs.raw_iter() {
                    if let Some(ref_) = item.as_obj_ref() {
                        any = true;
                        if !is_ocg_active(ref_.into()) {
                            return true;
                        }
                    }
                }
                !any
            }
            OcmdPolicy::AllOff => {
                for item in ocgs.raw_iter() {
                    if let Some(ref_) = item.as_obj_ref()
                        && is_ocg_active(ref_.into())
                    {
                        return false;
                    }
                }
                true
            }
        };
    }

    if let Some(single) = ocmd.get_ref(OCGS) {
        let is_active = is_ocg_active(single.into());
        match policy {
            OcmdPolicy::AllOn | OcmdPolicy::AnyOn => is_active,
            OcmdPolicy::AnyOff | OcmdPolicy::AllOff => !is_active,
        }
    } else {
        true
    }
}

/// Evaluate a visibility expression by ISO 32000-2 8.11.2.2.2.
///
/// Malformed input and runaway nesting fail open: content is shown rather than hidden.
fn eval_ve<'a>(
    ve: &Array<'a>,
    depth: u32,
    budget: &mut u32,
    is_ocg_active: &dyn Fn(ObjectIdentifier) -> bool,
) -> bool {
    if depth > 32 || *budget == 0 {
        return true;
    }
    *budget -= 1;

    let mut operands = ve.raw_iter();
    // Resolves references in lockstep with `operands` so an indirect operator name or nested
    // array can be told from an OCG reference.
    let mut resolved = ve.flex_iter();
    if operands.next().is_none() {
        return true;
    }
    let Some(Object::Name(operator)) = resolved.next::<Object<'a>>() else {
        return true;
    };

    match operator.as_ref() {
        b"And" => {
            for operand in operands {
                let resolved = resolved.next::<Object<'a>>();
                if eval_ve_operand(operand, resolved, depth, budget, is_ocg_active) == Some(false) {
                    return false;
                }
            }
            true
        }
        b"Or" => {
            for operand in operands {
                let resolved = resolved.next::<Object<'a>>();
                if eval_ve_operand(operand, resolved, depth, budget, is_ocg_active) == Some(true) {
                    return true;
                }
            }
            false
        }
        b"Not" => {
            for operand in operands {
                let resolved = resolved.next::<Object<'a>>();
                if let Some(value) =
                    eval_ve_operand(operand, resolved, depth, budget, is_ocg_active)
                {
                    return !value;
                }
            }
            true
        }
        _ => true,
    }
}

fn eval_ve_operand<'a>(
    operand: MaybeRef<Object<'a>>,
    resolved: Option<Object<'a>>,
    depth: u32,
    budget: &mut u32,
    is_ocg_active: &dyn Fn(ObjectIdentifier) -> bool,
) -> Option<bool> {
    match operand {
        MaybeRef::NotRef(Object::Array(nested)) => {
            Some(eval_ve(&nested, depth + 1, budget, is_ocg_active))
        }
        MaybeRef::Ref(ref_) => match resolved {
            Some(Object::Array(nested)) => Some(eval_ve(&nested, depth + 1, budget, is_ocg_active)),
            _ => Some(is_ocg_active(ref_.into())),
        },
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
enum BaseState {
    On,
    Off,
    Unchanged,
}

impl BaseState {
    fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"ON" => Some(Self::On),
            b"OFF" => Some(Self::Off),
            b"Unchanged" => Some(Self::Unchanged),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
enum OcmdPolicy {
    AllOn,
    AnyOn,
    AnyOff,
    AllOff,
}

impl OcmdPolicy {
    fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"AllOn" => Some(Self::AllOn),
            b"AnyOn" => Some(Self::AnyOn),
            b"AnyOff" => Some(Self::AnyOff),
            b"AllOff" => Some(Self::AllOff),
            _ => None,
        }
    }
}
