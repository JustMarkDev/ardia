use super::Renderer;
use hayro_interpret::Paint;
use hayro_interpret::encode::{EncodedShadingType, texture_dimensions};
use hayro_interpret::gradient::SvgGradientKind;
use hayro_interpret::color::{AlphaColor as HayroColor, ColorComponents};
use hayro_interpret::pattern::{Pattern, ShadingPattern};
use hayro_interpret::shading::ShadingType;
use hayro_interpret::util::x_y_advances;
use kurbo::{Affine, BezPath, Point, Rect};
use std::sync::Arc;
use vello_cpu::color::{AlphaColor, DynamicColor, Srgb};
use vello_cpu::peniko::{ColorStop, Gradient, ImageQuality, ImageSampler};
use vello_cpu::{Image, ImageSource, PaintType, PixelMetadata, Pixmap, peniko};

impl Renderer<'_> {
    #[must_use]
    pub(super) fn set_paint(
        &mut self,
        paint: &Paint<'_>,
        path_bbox: impl Fn() -> Rect,
        is_stroke: bool,
    ) -> Option<BezPath> {
        let mut paint_transform = Affine::IDENTITY;
        // A native gradient's: the path transform's inverse and the gradient's device transform.
        let mut gradient_at = None;
        let mut clip_path = None;

        let paint: PaintType = match paint.clone() {
            Paint::Color(c) => {
                let c = c.to_rgba().to_rgba8();
                AlphaColor::from_rgba8(c[0], c[1], c[2], c[3]).into()
            }
            Paint::Pattern(p) => {
                let path_transform = self.ctx.transform();
                let bbox = {
                    let mut bbox = path_transform.transform_rect_bbox(path_bbox());

                    if is_stroke {
                        // Try to account for stroke in bbox.
                        let (a1, a2) = x_y_advances(path_transform);
                        let factor = a1.length().max(a2.length()) * self.ctx.stroke().width;
                        bbox = bbox.inflate(factor, factor);
                    }

                    bbox.intersect(Rect::new(
                        0.0,
                        0.0,
                        self.ctx.width() as f64,
                        self.ctx.height() as f64,
                    ))
                };

                match *p {
                    Pattern::Shading(s) => {
                        const NATIVE_GRADIENT_TOLERANCE: f32 = 0.01;

                        clip_path = s.shading.clip_path.clone();
                        if let Some((pixmap, transform)) = mesh_texture(&s, bbox) {
                            paint_transform = path_transform.inverse() * transform;
                            PaintType::Image(Image {
                                image: ImageSource::Pixmap(Arc::new(pixmap)),
                                sampler: ImageSampler {
                                    x_extend: peniko::Extend::Repeat,
                                    y_extend: peniko::Extend::Repeat,
                                    quality: ImageQuality::Medium,
                                    alpha: 1.0,
                                },
                            })
                        } else {
                        let encoded = s.encode();

                        if let EncodedShadingType::RadialAxial(gradient) = &encoded.shading_type
                            && let Some(native) =
                                gradient.as_svg_gradient(&encoded, bbox, NATIVE_GRADIENT_TOLERANCE)
                        {
                            gradient_at = Some((path_transform.inverse(), native.transform));

                            let stops = native
                                .stops
                                .iter()
                                .map(|stop| ColorStop {
                                    offset: stop.offset,
                                    color: DynamicColor::from_alpha_color(AlphaColor::<Srgb>::new(
                                        stop.color,
                                    )),
                                })
                                .collect::<Vec<_>>();

                            let gradient = match native.kind {
                                SvgGradientKind::Linear { start, end } => {
                                    Gradient::new_linear(start, end)
                                }
                                SvgGradientKind::Radial {
                                    start_center,
                                    start_radius,
                                    end_center,
                                    end_radius,
                                } => Gradient::new_two_point_radial(
                                    start_center,
                                    start_radius,
                                    end_center,
                                    end_radius,
                                ),
                            }
                            .with_extend(peniko::Extend::Pad)
                            .with_stops(stops.as_slice());

                            PaintType::Gradient(gradient)
                        } else {
                            let (width, height) = texture_dimensions(bbox, 1.0);
                            let mut image = Vec::with_capacity(width as usize * height as usize);
                            let mut may_have_transparency = false;
                            let (width, height, transform) =
                                encoded.sample_texture(bbox, 1.0, |sample| {
                                    let pixel =
                                        AlphaColor::<Srgb>::new(sample).premultiply().to_rgba8();
                                    may_have_transparency |= pixel.a != 255;
                                    image.push(pixel);
                                });
                            paint_transform = path_transform.inverse() * transform;

                            let pixmap = Pixmap::from_parts(
                                bytemuck::cast_vec(image),
                                width as u16,
                                height as u16,
                                PixelMetadata {
                                    may_have_transparency,
                                    ..Default::default()
                                },
                            );

                            let image = Image {
                                image: ImageSource::Pixmap(Arc::new(pixmap)),
                                sampler: ImageSampler {
                                    x_extend: peniko::Extend::Repeat,
                                    y_extend: peniko::Extend::Repeat,
                                    quality: ImageQuality::Medium,
                                    alpha: 1.0,
                                },
                            };

                            PaintType::Image(image)
                        }
                        }
                    }
                    Pattern::Tiling(t) => {
                        let (image, transform) = self.tiling_paint(&t, bbox, is_stroke);
                        paint_transform = path_transform.inverse() * transform;

                        PaintType::Image(image)
                    }
                }
            }
        };

        // A shading or pattern drawn into a texture at this scale's pixels: a list keeps its scale.
        if matches!(paint, PaintType::Image(_)) && self.ctx.recording() {
            self.ctx.scale_bound();
        }
        match gradient_at {
            Some((inverse, gradient)) => self.ctx.set_gradient_transform(inverse, gradient),
            None => self.ctx.set_paint_transform(paint_transform),
        }
        self.ctx.set_paint(paint);

        clip_path
    }
}
/// Points per side of the grid a patch is cut into at most (hayro's own fixed grid).
const PATCH_GRID_MAX: usize = 20;
/// Device pixels per grid step of a patch: smaller patches get fewer triangles.
const PATCH_STEP_PX: f64 = 3.0;

/// A mesh shading (types 4 to 7) drawn straight into a texture over `bbox` (device pixels):
/// patches outside `bbox` are skipped, each patch is cut into as many triangles as its size on
/// screen needs, and pixels are written as triangles are rasterised. hayro's `encode` keeps every
/// triangle of the mesh and a hash-map entry per device pixel it covers, whatever is drawn: a
/// transit map's mesh took 1.1 GB at a quarter scale. `None` for other shadings.
fn mesh_texture(s: &ShadingPattern, bbox: Rect) -> Option<(Pixmap, Affine)> {
    let function = match s.shading.shading_type.as_ref() {
        ShadingType::TriangleMesh { function, .. } | ShadingType::CoonsPatchMesh { function, .. } | ShadingType::TensorProductPatchMesh { function, .. } => function,
        _ => return None,
    };
    let (w, h) = texture_dimensions(bbox, 1.0);
    let space = &s.shading.color_space;
    // As hayro's `EncodedShadingPattern::sample`: opacity, then the transfer function.
    let finish = |c: HayroColor| {
        let mut k = c.components();
        k[3] *= s.opacity;
        if let Some(tf) = &s.transfer_function {
            k = tf.apply(&HayroColor::new(k)).components();
        }
        AlphaColor::<Srgb>::new(k).premultiply().to_rgba8()
    };
    let background = finish(s.shading.background.as_ref().map_or(HayroColor::TRANSPARENT, |b| space.to_rgba(b, 1.0)));
    let mut px = vec![background; w as usize * h as usize];
    let mut out = [0.0f32; 16];
    let mut shade = |comps: &[f32]| match function {
        Some(f) => {
            let n = f.num_outputs().min(out.len());
            f.eval(comps, &mut out[..n]).map(|_| finish(space.to_rgba(&out[..n], 1.0)))
        }
        None => Some(finish(space.to_rgba(comps, 1.0))),
    };
    let m = s.matrix;
    let mut comps: ColorComponents = Default::default();
    // One triangle, device points with their color components: pixels whose centres it covers.
    let mut fill = |a: (Point, &[f32]), b: (Point, &[f32]), c: (Point, &[f32])| {
        let area = (b.0.x - a.0.x) * (c.0.y - a.0.y) - (b.0.y - a.0.y) * (c.0.x - a.0.x);
        if area.abs() < 1e-9 {
            return;
        }
        let x0 = (a.0.x.min(b.0.x).min(c.0.x) - bbox.x0).floor().max(0.0) as i64;
        let x1 = ((a.0.x.max(b.0.x).max(c.0.x) - bbox.x0).ceil() as i64).min(w as i64);
        let y0 = (a.0.y.min(b.0.y).min(c.0.y) - bbox.y0).floor().max(0.0) as i64;
        let y1 = ((a.0.y.max(b.0.y).max(c.0.y) - bbox.y0).ceil() as i64).min(h as i64);
        for y in y0..y1 {
            let py = bbox.y0 + y as f64 + 0.5;
            for x in x0..x1 {
                let px_ = bbox.x0 + x as f64 + 0.5;
                let wa = ((b.0.x - px_) * (c.0.y - py) - (b.0.y - py) * (c.0.x - px_)) / area;
                let wb = ((c.0.x - px_) * (a.0.y - py) - (c.0.y - py) * (a.0.x - px_)) / area;
                let wc = 1.0 - wa - wb;
                if wa < 0.0 || wb < 0.0 || wc < 0.0 {
                    continue;
                }
                comps.clear();
                comps.extend(a.1.iter().zip(b.1).zip(c.1).map(|((&ca, &cb), &cc)| (wa * ca as f64 + wb * cb as f64 + wc * cc as f64) as f32));
                if let Some(p) = shade(&comps) {
                    px[y as usize * w as usize + x as usize] = p;
                }
            }
        }
    };
    let visible = |r: Rect| r.x1 >= bbox.x0 && r.x0 <= bbox.x1 && r.y1 >= bbox.y0 && r.y0 <= bbox.y1;
    // A patch (its unit square mapped to pattern space, and its colors at a unit point): cut
    // into a grid fine enough for its size on screen, then two triangles per cell.
    let mut patch = |control: &[Point], map: &dyn Fn(Point) -> Point, colors: &dyn Fn(Point) -> ColorComponents| {
        let r = control.iter().map(|p| m * *p).fold(Rect::new(f64::MAX, f64::MAX, f64::MIN, f64::MIN), |r, p| r.union_pt(p));
        if !visible(r) {
            return;
        }
        let steps = ((r.width().max(r.height()) / PATCH_STEP_PX).ceil() as usize).clamp(1, PATCH_GRID_MAX - 1);
        let n = steps + 1;
        let at = |i: usize, j: usize| {
            let uv = Point::new(i as f64 / steps as f64, j as f64 / steps as f64);
            (m * map(uv), colors(uv))
        };
        let grid: Vec<(Point, ColorComponents)> = (0..n).flat_map(|i| (0..n).map(move |j| (i, j))).map(|(i, j)| at(i, j)).collect();
        for i in 0..steps {
            for j in 0..steps {
                let (p00, p10, p01, p11) = (&grid[i * n + j], &grid[(i + 1) * n + j], &grid[i * n + j + 1], &grid[(i + 1) * n + j + 1]);
                fill((p00.0, &p00.1), (p10.0, &p10.1), (p01.0, &p01.1));
                fill((p10.0, &p10.1), (p11.0, &p11.1), (p01.0, &p01.1));
            }
        }
    };
    match s.shading.shading_type.as_ref() {
        ShadingType::TriangleMesh { triangles, .. } => {
            for t in triangles {
                let (a, b, c) = (m * t.p0.point, m * t.p1.point, m * t.p2.point);
                let r = Rect::from_points(a, b).union_pt(c);
                if visible(r) {
                    fill((a, &t.p0.colors), (b, &t.p1.colors), (c, &t.p2.colors));
                }
            }
        }
        ShadingType::CoonsPatchMesh { patches, .. } => {
            for p in patches {
                patch(&p.control_points, &|uv| p.map_coordinate(uv), &|uv| p.interpolate(uv));
            }
        }
        ShadingType::TensorProductPatchMesh { patches, .. } => {
            for p in patches {
                patch(&p.control_points, &|uv| p.map_coordinate(uv), &|uv| p.interpolate(uv));
            }
        }
        _ => return None,
    }
    let transparent = px.iter().any(|p| p.a != 255);
    let pixmap = Pixmap::from_parts(bytemuck::cast_vec(px), w as u16, h as u16, PixelMetadata { may_have_transparency: transparent, ..Default::default() });
    Some((pixmap, Affine::translate((bbox.x0, bbox.y0))))
}