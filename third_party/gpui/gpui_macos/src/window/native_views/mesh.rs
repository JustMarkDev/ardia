use objc2::{
    ffi, msg_send,
    rc::autoreleasepool,
    runtime::{AnyClass, AnyObject, Imp, Method, Sel},
    sel,
};
use std::{
    cell::Cell,
    ffi::{CStr, c_char, c_void},
    panic::AssertUnwindSafe,
    sync::OnceLock,
};

const FACTORY_ENCODING: &CStr =
    c"@56@0:8Q16r^{CAMeshVertex={CGPoint=dd}{CAPoint3D=ddd}}24Q32r^{CAMeshFace=[4I][4f]}40@48";
const VERTEX_READER_ENCODING: &CStr = c"{CAMeshVertex={CGPoint=dd}{CAPoint3D=ddd}}24@0:8Q16";
const LAYER_PROPERTY: &CStr = c"T@\"CAMeshTransform\",C";
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct MeshVertex {
    pub from: [f64; 2],
    pub to: [f64; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MeshFace {
    indices: [u32; 4],
    w: [f32; 4],
}

type Make = unsafe extern "C-unwind" fn(
    *const AnyClass,
    Sel,
    usize,
    *const MeshVertex,
    usize,
    *const MeshFace,
    *mut AnyObject,
) -> *mut AnyObject;
type Read = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize) -> MeshVertex;

struct Runtime {
    class: &'static AnyClass,
    make: Make,
    depth: usize,
}

unsafe impl Send for Runtime {}
unsafe impl Sync for Runtime {}

thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

fn encoding_of(method: *const Method) -> Option<&'static CStr> {
    if method.is_null() {
        return None;
    }
    let encoding = unsafe { ffi::method_getTypeEncoding(method) };
    (!encoding.is_null()).then(|| unsafe { CStr::from_ptr(encoding) })
}

fn inspect() -> Result<Runtime, &'static str> {
    let class = AnyClass::get(c"CAMeshTransform").ok_or("class")?;
    let make_sel = sel!(meshTransformWithVertexCount:vertices:faceCount:faces:depthNormalization:);
    let factory = unsafe { ffi::class_getClassMethod(class, make_sel) };
    if encoding_of(factory) != Some(FACTORY_ENCODING) {
        return Err("encoding");
    }
    let layer_class = AnyClass::get(c"CALayer").ok_or("class")?;
    let setter = unsafe { ffi::class_getInstanceMethod(layer_class, sel!(setMeshTransform:)) };
    let getter = unsafe { ffi::class_getInstanceMethod(layer_class, sel!(meshTransform)) };
    if setter.is_null() || getter.is_null() {
        return Err("setter");
    }
    let property = unsafe { ffi::class_getProperty(layer_class, c"meshTransform".as_ptr()) };
    if property.is_null() {
        return Err("setter");
    }
    let attributes = unsafe { ffi::property_getAttributes(property) };
    if attributes.is_null() || unsafe { CStr::from_ptr(attributes) } != LAYER_PROPERTY {
        return Err("setter");
    }
    let reader = unsafe { ffi::class_getInstanceMethod(class, sel!(vertexAtIndex:)) };
    if encoding_of(reader) != Some(VERTEX_READER_ENCODING) {
        return Err("layout");
    }
    let interpolates: bool = unsafe {
        msg_send![class, instancesRespondToSelector: sel!(CA_interpolateValue:byFraction:)]
    };
    if !interpolates {
        return Err("interpolation");
    }
    let constant = unsafe { dlsym(RTLD_DEFAULT, c"kCADepthNormalizationNone".as_ptr()) };
    if constant.is_null() {
        return Err("constant");
    }
    let depth = unsafe { *constant.cast::<*mut AnyObject>() };
    if depth.is_null() {
        return Err("constant");
    }
    let make_imp: Imp = unsafe { ffi::method_getImplementation(factory) }.ok_or("selector")?;
    let make: Make = unsafe { std::mem::transmute::<Imp, Make>(make_imp) };
    let read_imp: Imp = unsafe { ffi::method_getImplementation(reader) }.ok_or("layout")?;
    let read: Read = unsafe { std::mem::transmute::<Imp, Read>(read_imp) };
    let probe = [
        MeshVertex {
            from: [0., 0.],
            to: [0.125, 0.25, 0.],
        },
        MeshVertex {
            from: [1., 0.],
            to: [0.75, 0.0625, 0.],
        },
        MeshVertex {
            from: [0., 1.],
            to: [0.5, 1., 0.],
        },
        MeshVertex {
            from: [1., 1.],
            to: [1., 0.875, 0.],
        },
    ];
    let face = MeshFace {
        indices: [0, 1, 3, 2],
        w: [0.; 4],
    };
    let checked = objc2::exception::catch(AssertUnwindSafe(|| {
        autoreleasepool(|_| unsafe {
            let mesh = make(
                class,
                make_sel,
                probe.len(),
                probe.as_ptr(),
                1,
                &face,
                depth,
            );
            if mesh.is_null() {
                return Err("construction");
            }
            let is_mesh: bool = msg_send![mesh, isKindOfClass: class];
            if !is_mesh {
                return Err("construction");
            }
            for (index, vertex) in probe.iter().enumerate() {
                let back = read(mesh, sel!(vertexAtIndex:), index);
                if back.from != vertex.from || back.to[..2] != vertex.to[..2] {
                    return Err("layout");
                }
            }
            Ok(())
        })
    }));
    match checked {
        Ok(Ok(())) => Ok(Runtime {
            class,
            make,
            depth: depth as usize,
        }),
        Ok(Err(reason)) => Err(reason),
        Err(_) => Err("exception"),
    }
}

fn runtime() -> Result<&'static Runtime, &'static str> {
    static RUNTIME: OnceLock<Result<Runtime, &'static str>> = OnceLock::new();
    RUNTIME
        .get_or_init(inspect)
        .as_ref()
        .map_err(|reason| *reason)
}

pub(super) fn available() -> bool {
    !FAILED.with(Cell::get) && runtime().is_ok()
}

pub(super) fn mesh_faces(rows: usize, columns: usize) -> Option<Vec<[u32; 4]>> {
    let stride = columns + 1;
    let count = (rows + 1) * stride;
    let mut faces = Vec::with_capacity(rows * columns);
    for r in 0..rows {
        for c in 0..columns {
            let a = r * stride + c;
            let d = (r + 1) * stride + c;
            if d + 1 >= count {
                return None;
            }
            faces.push([a, a + 1, d + 1, d].map(|index| index as u32));
        }
    }
    Some(faces)
}

pub(super) fn vertices_are_valid(vertices: &[MeshVertex]) -> bool {
    let within = |v: f64, lo: f64, hi: f64| v.is_finite() && (lo..=hi).contains(&v);
    vertices.iter().all(|vertex| {
        within(vertex.from[0], -1., 2.)
            && within(vertex.from[1], -1., 2.)
            && within(vertex.to[0], -4., 5.)
            && within(vertex.to[1], -4., 5.)
    })
}

pub(super) fn apply(
    layer: *mut AnyObject,
    vertices: &[MeshVertex],
    rows: usize,
    columns: usize,
) -> bool {
    let Ok(runtime) = runtime() else {
        return false;
    };
    if layer.is_null()
        || FAILED.with(Cell::get)
        || vertices.len() != (rows + 1) * (columns + 1)
        || !vertices_are_valid(vertices)
    {
        return false;
    }
    let Some(faces) = mesh_faces(rows, columns) else {
        return false;
    };
    let faces: Vec<MeshFace> = faces
        .into_iter()
        .map(|indices| MeshFace {
            indices,
            w: [0.; 4],
        })
        .collect();
    let make_sel = sel!(meshTransformWithVertexCount:vertices:faceCount:faces:depthNormalization:);
    let applied = objc2::exception::catch(AssertUnwindSafe(|| {
        autoreleasepool(|_| unsafe {
            let mesh = (runtime.make)(
                runtime.class,
                make_sel,
                vertices.len(),
                vertices.as_ptr(),
                faces.len(),
                faces.as_ptr(),
                runtime.depth as *mut AnyObject,
            );
            if mesh.is_null() {
                return false;
            }
            let is_mesh: bool = msg_send![mesh, isKindOfClass: runtime.class];
            if !is_mesh {
                return false;
            }
            let _: () = msg_send![layer, setMeshTransform: mesh];
            true
        })
    }));
    let applied = matches!(applied, Ok(true));
    if !applied {
        FAILED.with(|failed| failed.set(true));
        clear(layer);
    }
    applied
}

pub(super) fn clear(layer: *mut AnyObject) {
    if layer.is_null() || runtime().is_err() {
        return;
    }
    let _ = objc2::exception::catch(AssertUnwindSafe(|| unsafe {
        let none: *mut AnyObject = std::ptr::null_mut();
        let _: () = msg_send![layer, setMeshTransform: none];
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_face_of_a_grid_names_four_corners_in_order() {
        let faces = mesh_faces(2, 3).unwrap();
        assert_eq!(faces.len(), 6);
        assert_eq!(faces[0], [0, 1, 5, 4]);
        assert_eq!(faces[5], [6, 7, 11, 10]);
        assert!(faces.iter().flatten().all(|index| *index < 12));
    }

    #[test]
    fn vertices_outside_the_bounds_the_runtime_takes_are_refused() {
        let good = MeshVertex {
            from: [0.5, 0.5],
            to: [-3., 4.5, 0.],
        };
        assert!(vertices_are_valid(&[good]));
        let far = MeshVertex {
            from: [0.5, 0.5],
            to: [6., 0., 0.],
        };
        assert!(!vertices_are_valid(&[far]));
        let nan = MeshVertex {
            from: [f64::NAN, 0.],
            to: [0., 0., 0.],
        };
        assert!(!vertices_are_valid(&[nan]));
    }

    #[test]
    fn the_private_mesh_runtime_is_either_checked_whole_or_refused() {
        match runtime() {
            Ok(runtime) => assert_eq!(runtime.class.name(), c"CAMeshTransform"),
            Err(reason) => assert!(!reason.is_empty()),
        }
    }
}
