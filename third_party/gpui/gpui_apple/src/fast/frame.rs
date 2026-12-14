use super::{
    AtlasTextureId, CFRetained, CVMetalTexture, DevicePixels, GlobalInputIndex, GroupPipelines,
    GroupTarget, InstanceBindings, InstanceBufferWriter, MTLClearColor, MTLCommandBuffer,
    MTLPixelFormat, MTLRenderCommandEncoder, MTLTexture, MTLViewport, MetalRenderer, PaintedPath,
    Pipelines, PrimitiveBatch, ProtocolObject, Range, Result, Scene, SceneBatch, Size, mem, ptr,
    quad_depth, quad_depth_scale, size, write_instances,
};
use anyhow::Context as _;
use std::rc::Rc;

pub(super) type ClipGroups = Vec<(usize, Rc<Vec<Option<GroupTarget>>>)>;

impl MetalRenderer {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_fast_scene(
        &mut self,
        scene: &Scene,
        instance_bindings: &InstanceBindings,
        writer: &mut InstanceBufferWriter,
        texture: &ProtocolObject<dyn MTLTexture>,
        viewport_size: Size<DevicePixels>,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        clear: MTLClearColor,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
    ) -> Result<()> {
        let format = texture.pixelFormat();
        let mut next_group_texture = 0;
        let group_targets = self.encode_groups(
            scene,
            (format, viewport_size),
            command_buffer,
            writer,
            surface_textures,
            &mut next_group_texture,
            &[],
        )?;
        let depth_texture = self.group_depth_texture_matching(texture)?;
        let pipelines = self.pipelines.clone();
        let groups = if scene.groups.is_empty() {
            None
        } else {
            Some(self.group_pipelines(format, false)?)
        };
        self.encode_pass(
            scene,
            instance_bindings,
            texture,
            viewport_size,
            [0., 0.],
            clear,
            &depth_texture,
            &group_targets,
            surface_textures,
            command_buffer,
            (&pipelines, groups.as_deref()),
            writer,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_clip_groups(
        &mut self,
        scene: &Scene,
        target: (MTLPixelFormat, Size<DevicePixels>),
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        writer: &mut InstanceBufferWriter,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        next_group_texture: &mut usize,
    ) -> Result<()> {
        for child in crate::fast::rounded_clip::child_scenes(scene) {
            let key = child as *const Scene as usize;
            if self.fast_clip_groups.iter().any(|(seen, _)| *seen == key) {
                continue;
            }
            if !child.groups.is_empty() {
                let targets = self.encode_groups(
                    child,
                    target,
                    command_buffer,
                    writer,
                    surface_textures,
                    next_group_texture,
                    &[],
                )?;
                self.fast_clip_groups.push((key, Rc::new(targets)));
            }
            self.encode_clip_groups(
                child,
                target,
                command_buffer,
                writer,
                surface_textures,
                next_group_texture,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_batches(
        &mut self,
        scene: &Scene,
        instance_bindings: &InstanceBindings,
        writer: &mut InstanceBufferWriter,
        (viewport_size, origin): (Size<DevicePixels>, [f32; 2]),
        command_encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        group_targets: &[Option<GroupTarget>],
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        (pipelines, group_pipelines): (&Pipelines, Option<&GroupPipelines>),
        clips: &mut Vec<crate::fast::rounded_clip::Clip>,
        parent_depth: Option<f64>,
    ) -> Result<()> {
        self.fast_layers.note_composited(scene);
        let depth_scale = if parent_depth.is_some() {
            0.
        } else {
            quad_depth_scale(scene.quads.len())
        };
        let viewport = [
            viewport_size,
            size(
                DevicePixels(origin[0] as i32),
                DevicePixels(origin[1] as i32),
            ),
        ];
        // SAFETY: Metal copies all three values, which match every vertex shader's
        // `GlobalInputIndex_ViewportSize`, `GlobalInputIndex_DepthScale` and `GlobalInputIndex_PassOrigin` arguments.
        unsafe {
            command_encoder.setVertexBytes_length_atIndex(
                ptr::NonNull::from(&viewport).cast(),
                mem::size_of_val(&viewport),
                GlobalInputIndex::ViewportSize as usize,
            );
            command_encoder.setFragmentBytes_length_atIndex(
                ptr::NonNull::from(&origin).cast(),
                mem::size_of_val(&origin),
                GlobalInputIndex::PassOrigin as usize,
            );
            command_encoder.setVertexBytes_length_atIndex(
                ptr::NonNull::from(&depth_scale).cast(),
                mem::size_of_val(&depth_scale),
                GlobalInputIndex::DepthScale as usize,
            );
        }

        if parent_depth.is_none() {
            self.draw_opaque_quads(
                pipelines,
                scene.quads.len(),
                instance_bindings,
                command_encoder,
            );
        }
        command_encoder.setDepthStencilState(Some(&self.depth_test_state));

        let set_viewport = |znear: f64, zfar: f64| {
            command_encoder.setViewport(MTLViewport {
                originX: 0.0,
                originY: 0.0,
                width: i32::from(viewport_size.width) as f64,
                height: i32::from(viewport_size.height) as f64,
                znear,
                zfar,
            });
        };

        let mut quad_cursor: u32 = 0;
        let mut path_tile_cursor = 0;
        for batch in scene.batches_with_groups() {
            let batch = match batch {
                SceneBatch::Group(index) => {
                    let depth =
                        parent_depth.unwrap_or_else(|| quad_depth(quad_cursor, depth_scale) as f64);
                    set_viewport(depth, depth);
                    if let Some(Some(target)) = group_targets.get(index)
                        && let Some(group_pipelines) = group_pipelines
                    {
                        self.draw_group(group_pipelines, target, command_encoder);
                    }
                    continue;
                }
                SceneBatch::Primitives(batch) => batch,
            };
            let (znear, zfar) = if let Some(depth) = parent_depth {
                (depth, depth)
            } else if matches!(&batch, PrimitiveBatch::Quads(_)) {
                (0.0, 1.0)
            } else {
                let depth = quad_depth(quad_cursor, depth_scale) as f64;
                (depth, depth)
            };
            set_viewport(znear, zfar);

            match batch {
                PrimitiveBatch::Shadows(range) => {
                    self.draw_shadows(pipelines, range, instance_bindings, command_encoder)
                }
                PrimitiveBatch::Quads(range) => {
                    quad_cursor += range.len() as u32;
                    self.draw_quads(pipelines, range, instance_bindings, command_encoder)
                }
                PrimitiveBatch::Paths(range) => {
                    let tiles_start = path_tile_cursor;
                    path_tile_cursor += scene.paths[range]
                        .iter()
                        .map(PaintedPath::tile_count)
                        .sum::<usize>();
                    self.draw_path_tiles(
                        pipelines,
                        tiles_start..path_tile_cursor,
                        instance_bindings,
                        command_encoder,
                    )
                }
                PrimitiveBatch::Underlines(range) => {
                    self.draw_underlines(pipelines, range, instance_bindings, command_encoder)
                }
                PrimitiveBatch::MonochromeSprites { texture_id, range } => self
                    .draw_monochrome_sprites(
                        pipelines,
                        texture_id,
                        range,
                        instance_bindings,
                        command_encoder,
                    ),
                PrimitiveBatch::PolychromeSprites { texture_id, range } => {
                    let clipped = self.draw_clip_group(
                        scene,
                        texture_id,
                        range.clone(),
                        writer,
                        (viewport_size, origin),
                        command_encoder,
                        surface_textures,
                        (pipelines, group_pipelines),
                        clips,
                        znear,
                    )?;
                    if clipped {
                        // SAFETY: Metal copies the live value into the vertex
                        // shaders' `GlobalInputIndex_DepthScale` slot.
                        unsafe {
                            command_encoder.setVertexBytes_length_atIndex(
                                ptr::NonNull::from(&depth_scale).cast(),
                                mem::size_of_val(&depth_scale),
                                GlobalInputIndex::DepthScale as usize,
                            );
                        }
                        self.fast_layers.note_composited(scene);
                    } else {
                        self.draw_polychrome_sprites(
                            pipelines,
                            texture_id,
                            range,
                            instance_bindings,
                            command_encoder,
                        );
                    }
                }
                PrimitiveBatch::Surfaces(range) => {
                    self.draw_surfaces(
                        pipelines,
                        &scene.surfaces[range.clone()],
                        range.start,
                        instance_bindings,
                        command_encoder,
                        surface_textures,
                    )?;
                }
                PrimitiveBatch::NativeViews(range) => {
                    self.draw_native_views(pipelines, range, instance_bindings, command_encoder)
                }
                PrimitiveBatch::SubpixelSprites { .. } => unreachable!(),
            }
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_clip_group(
        &mut self,
        scene: &Scene,
        texture_id: AtlasTextureId,
        range: Range<usize>,
        writer: &mut InstanceBufferWriter,
        pass: (Size<DevicePixels>, [f32; 2]),
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        pipelines: (&Pipelines, Option<&GroupPipelines>),
        clips: &mut Vec<crate::fast::rounded_clip::Clip>,
        parent_depth: f64,
    ) -> Result<bool> {
        let Some(frame) = crate::fast::rounded_clip::group(scene, texture_id) else {
            return Ok(false);
        };
        let child = frame.content.scene().context("rounded clip content")?;
        let radii = crate::fast::rounded_clip::vertical_radii(child)?;
        let child_bindings = write_instances(child, writer)?;
        let key = child as *const Scene as usize;
        let child_groups = self
            .fast_clip_groups
            .iter()
            .find(|(scene, _)| *scene == key)
            .map(|(_, targets)| targets.clone());
        let child_groups = child_groups.as_deref().map_or(&[][..], Vec::as_slice);
        for sprite in &scene.polychrome_sprites[range] {
            clips.push(crate::fast::rounded_clip::Clip::new(sprite, radii));
            crate::fast::rounded_clip::bind(encoder, clips, &self.device)?;
            let drawn = self.encode_batches(
                child,
                &child_bindings,
                writer,
                pass,
                encoder,
                child_groups,
                surface_textures,
                pipelines,
                clips,
                Some(parent_depth),
            );
            clips.pop();
            drawn?;
        }
        crate::fast::rounded_clip::bind(encoder, clips, &self.device)?;
        Ok(true)
    }
}
