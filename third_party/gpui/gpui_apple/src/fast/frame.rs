use super::{
    BufferBinding, CFRetained, CVMetalTexture, DevicePixels, GroupInputIndex, GroupTarget,
    InstanceBindings, InstanceBufferWriter, MTLClearColor, MTLCommandBuffer, MTLPixelFormat,
    MTLPrimitiveType, MTLRenderCommandEncoder, MTLRenderPipelineState, MTLTexture, MetalRenderer,
    PaintedPath, PassUniforms, Pipelines, PrimitiveBatch, ProtocolObject, Range, Result, Retained,
    Scene, SceneBatch, Size, mem, ptr,
    uber::{FLAG_CLIPPED, Run, TextureKey, fold_clear_background},
    write_instances,
};
use anyhow::Context as _;
use smallvec::SmallVec;
use std::rc::Rc;

pub(super) struct EncoderState<'a> {
    pub(super) encoder: &'a ProtocolObject<dyn MTLRenderCommandEncoder>,
    pipeline: *const ProtocolObject<dyn MTLRenderPipelineState>,
    vertex: [Option<BufferBinding>; 5],
    fragment: [Option<BufferBinding>; 5],
    textures: [*const ProtocolObject<dyn MTLTexture>; 9],
    uniforms_bytes: usize,
    last_uniforms: PassUniforms,
    pub(super) clipped: bool,
}

impl<'a> EncoderState<'a> {
    pub(super) fn new(
        encoder: &'a ProtocolObject<dyn MTLRenderCommandEncoder>,
        clipped: bool,
    ) -> Self {
        Self {
            encoder,
            pipeline: ptr::null(),
            vertex: [None; 5],
            fragment: [None; 5],
            textures: [ptr::null(); 9],
            uniforms_bytes: 0,
            last_uniforms: PassUniforms::default(),
            clipped,
        }
    }

    pub(super) fn invalidate_group_state(&mut self) {
        self.vertex[GroupInputIndex::Group as usize] = None;
        self.textures[GroupInputIndex::Texture as usize] = ptr::null();
        self.textures[GroupInputIndex::Mask as usize] = ptr::null();
    }

    pub(super) fn invalidate_surface_state(&mut self) {
        self.textures[super::SurfaceInputIndex::YTexture as usize] = ptr::null();
        self.textures[super::SurfaceInputIndex::CbCrTexture as usize] = ptr::null();
    }

    #[inline(always)]
    pub(super) fn solid_uniforms(&mut self, uniforms: &PassUniforms) {
        if self.uniforms_bytes == 0
            || self.last_uniforms.inv_viewport != uniforms.inv_viewport
            || self.last_uniforms.pass_origin != uniforms.pass_origin
        {
            self.uniforms_bytes = 16;
            self.last_uniforms.inv_viewport = uniforms.inv_viewport;
            self.last_uniforms.pass_origin = uniforms.pass_origin;
            unsafe {
                self.encoder.setVertexBytes_length_atIndex(
                    ptr::NonNull::from(uniforms).cast(),
                    16,
                    super::GlobalInputIndex::ViewportSize as usize,
                );
            }
        }
    }

    #[inline(always)]
    pub(super) fn uniforms(&mut self, uniforms: &PassUniforms) {
        if self.uniforms_bytes < mem::size_of::<PassUniforms>() || self.last_uniforms != *uniforms {
            self.uniforms_bytes = mem::size_of::<PassUniforms>();
            self.last_uniforms = *uniforms;
            unsafe {
                self.encoder.setVertexBytes_length_atIndex(
                    ptr::NonNull::from(uniforms).cast(),
                    mem::size_of::<PassUniforms>(),
                    super::GlobalInputIndex::ViewportSize as usize,
                );
            }
        }
    }

    #[inline(always)]
    pub(super) fn pipeline(&mut self, pipeline: &ProtocolObject<dyn MTLRenderPipelineState>) {
        if !ptr::eq(self.pipeline, pipeline) {
            self.pipeline = pipeline;
            self.encoder.setRenderPipelineState(pipeline);
        }
    }

    #[inline(always)]
    pub(super) fn vertex(&mut self, index: usize, binding: BufferBinding) {
        match self.vertex[index] {
            Some(prev) if prev == binding => {}
            Some(prev) if prev.buffer == binding.buffer => {
                self.vertex[index] = Some(binding);
                unsafe {
                    self.encoder
                        .setVertexBufferOffset_atIndex(binding.offset, index);
                }
            }
            _ => {
                self.vertex[index] = Some(binding);
                unsafe {
                    self.encoder.setVertexBuffer_offset_atIndex(
                        Some(&*binding.buffer),
                        binding.offset,
                        index,
                    );
                }
            }
        }
    }

    #[inline(always)]
    pub(super) fn fragment(&mut self, index: usize, binding: BufferBinding) {
        match self.fragment[index] {
            Some(prev) if prev == binding => {}
            Some(prev) if prev.buffer == binding.buffer => {
                self.fragment[index] = Some(binding);
                unsafe {
                    self.encoder
                        .setFragmentBufferOffset_atIndex(binding.offset, index);
                }
            }
            _ => {
                self.fragment[index] = Some(binding);
                unsafe {
                    self.encoder.setFragmentBuffer_offset_atIndex(
                        Some(&*binding.buffer),
                        binding.offset,
                        index,
                    );
                }
            }
        }
    }

    #[inline(always)]
    pub(super) fn textures(&mut self, desired: &[*const ProtocolObject<dyn MTLTexture>; 9]) {
        let mut first = 9usize;
        let mut last = 0usize;
        for i in 0..9 {
            if self.textures[i] != desired[i] {
                if first == 9 {
                    first = i;
                }
                last = i;
            }
        }
        if first == 9 {
            return;
        }
        self.textures = *desired;
        if first == last {
            unsafe {
                self.encoder
                    .setFragmentTexture_atIndex(Some(&*desired[first]), first);
            }
        } else {
            let count = last - first + 1;
            let slice = &desired[first..=last];
            unsafe {
                self.encoder.setFragmentTextures_withRange(
                    ptr::NonNull::from(slice).cast(),
                    super::NSRange {
                        location: first,
                        length: count,
                    },
                );
            }
        }
    }

    #[inline(always)]
    pub(super) fn draw(&self, instances: Range<usize>) {
        unsafe {
            self.encoder
                .drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                    MTLPrimitiveType::TriangleStrip,
                    0,
                    4,
                    instances.len(),
                    instances.start,
                );
        }
    }
}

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
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
    ) -> Result<()> {
        let format = texture.pixelFormat();
        let mut next_group_texture = 0;
        let group_targets = self.encode_groups(
            scene,
            (format, viewport_size),
            command_buffer,
            writer,
            surface_textures,
            owned_textures,
            &mut next_group_texture,
            &[],
        )?;
        let pipelines = self.pipelines.clone();
        self.encode_pass(
            scene,
            instance_bindings,
            texture,
            viewport_size,
            viewport_size,
            [0., 0.],
            clear,
            false,
            &group_targets,
            surface_textures,
            owned_textures,
            command_buffer,
            &pipelines,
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
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        next_group_texture: &mut usize,
    ) -> Result<()> {
        if scene.polychrome_sprites.is_empty() || scene.layers.frames.is_empty() {
            return Ok(());
        }
        let mut stack: SmallVec<[&Scene; 8]> = SmallVec::new();
        stack.push(scene);
        while let Some(current) = stack.pop() {
            if current.polychrome_sprites.is_empty() || current.layers.frames.is_empty() {
                continue;
            }
            for child in crate::fast::rounded_clip::child_scenes(current) {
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
                        owned_textures,
                        next_group_texture,
                        &[],
                    )?;
                    self.fast_clip_groups.push((key, Rc::new(targets)));
                }
                stack.push(child);
            }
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
        state: &mut EncoderState<'_>,
        group_targets: &[Option<GroupTarget>],
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        pipelines: &Pipelines,
        clips: &mut SmallVec<[crate::fast::rounded_clip::Clip; 4]>,
        skip_first_quad: bool,
    ) -> Result<()> {
        self.fast_layers.note_composited(scene);
        let has_poly_layers =
            !scene.polychrome_sprites.is_empty() && !scene.layers.frames.is_empty();
        let can_draw_mono = self.frame_caps.can_draw_mono;
        let can_draw_poly_atlas = self.frame_caps.can_draw_poly_atlas;
        let can_draw_poly = can_draw_poly_atlas || has_poly_layers;
        let simple_primitives = scene.shadows.is_empty()
            && scene.underlines.is_empty()
            && scene.subpixel_sprites.is_empty()
            && scene.paths.is_empty()
            && scene.surfaces.is_empty()
            && scene.native_views.is_empty()
            && scene.groups.is_empty();
        if !state.clipped
            && simple_primitives
            && (!can_draw_mono || scene.monochrome_sprites.is_empty())
            && scene.polychrome_sprites.len() == 1
            && let Some(frame) =
                crate::fast::rounded_clip::group(scene, scene.polychrome_sprites[0].tile.texture_id)
            && let Some(child) = frame.content.scene()
            && child.shadows.is_empty()
            && child.underlines.is_empty()
            && child.subpixel_sprites.is_empty()
            && child.paths.is_empty()
            && child.surfaces.is_empty()
            && child.native_views.is_empty()
            && child.groups.is_empty()
            && child.layers.frames.iter().all(|f| f.key.0 == u32::MAX)
            && let Ok(radii) = crate::fast::rounded_clip::vertical_radii(child)
        {
            let quads = if skip_first_quad && !scene.quads.is_empty() {
                &scene.quads[1..]
            } else {
                scene.quads.as_slice()
            };
            let child_mono = if can_draw_mono {
                child.monochrome_sprites.len()
            } else {
                0
            };
            let child_poly = if can_draw_poly_atlas {
                child.polychrome_sprites.len()
            } else {
                0
            };
            let total_cap = quads.len() + child.quads.len() + child_mono + child_poly;
            let extras = mem::take(&mut self.uber_extras);
            let mut run = Run::with_capacity(
                total_cap,
                false,
                writer,
                pipelines,
                self.shared,
                viewport_size,
                origin,
                extras,
            )?;
            let sprite = &scene.polychrome_sprites[0];
            let clip_order = sprite.order;
            let split = quads.partition_point(|q| q.order <= clip_order);
            clips.push(crate::fast::rounded_clip::Clip::new(sprite, radii));
            let clip_bound = crate::fast::rounded_clip::bind(state.encoder, clips, writer);
            state.clipped = true;
            let result = clip_bound.and_then(|()| {
                run.quads_slice_with::<0>(&mut self.hsla_cache, &quads[..split]);
                run.set_clipped(true);
                if child_mono == 0 && child_poly == 0 {
                    run.quads_slice_with::<FLAG_CLIPPED>(&mut self.hsla_cache, &child.quads);
                } else if child_poly == 0 {
                    run.quads_and_glyphs(self, writer, state, owned_textures, child, false)?;
                } else {
                    run.quads_and_sprites(
                        self,
                        writer,
                        state,
                        owned_textures,
                        child,
                        false,
                        child_mono > 0,
                        true,
                    )?;
                }
                run.set_clipped(false);
                run.quads_slice_with::<0>(&mut self.hsla_cache, &quads[split..]);
                run.flush_final(writer, state)
            });
            clips.pop();
            state.clipped = false;
            self.uber_extras = run.finish(writer);
            return result;
        }
        let extras = mem::take(&mut self.uber_extras);
        let mut run = Run::new(
            scene,
            skip_first_quad,
            can_draw_mono,
            can_draw_poly,
            state.clipped,
            writer,
            pipelines,
            self.shared,
            viewport_size,
            origin,
            extras,
        )?;
        if simple_primitives && !has_poly_layers {
            if !can_draw_poly || scene.polychrome_sprites.is_empty() {
                if !can_draw_mono || scene.monochrome_sprites.is_empty() {
                    run.quads_only(self, scene, skip_first_quad);
                    let result = run.flush_final(writer, state);
                    self.uber_extras = run.finish(writer);
                    return result;
                }
                let result = run
                    .quads_and_glyphs(self, writer, state, owned_textures, scene, skip_first_quad)
                    .and_then(|()| run.flush_final(writer, state));
                self.uber_extras = run.finish(writer);
                return result;
            }
            let result = run
                .quads_and_sprites(
                    self,
                    writer,
                    state,
                    owned_textures,
                    scene,
                    skip_first_quad,
                    can_draw_mono,
                    can_draw_poly,
                )
                .and_then(|()| run.flush_final(writer, state));
            self.uber_extras = run.finish(writer);
            return result;
        }
        if simple_primitives
            && (!can_draw_mono || scene.monochrome_sprites.is_empty())
            && scene.polychrome_sprites.len() == 1
            && let Some(frame) =
                crate::fast::rounded_clip::group(scene, scene.polychrome_sprites[0].tile.texture_id)
        {
            let quads = if skip_first_quad && !scene.quads.is_empty() {
                &scene.quads[1..]
            } else {
                scene.quads.as_slice()
            };
            let clip_order = scene.polychrome_sprites[0].order;
            let split = quads.partition_point(|q| q.order <= clip_order);
            if state.clipped {
                run.quads_slice_with::<FLAG_CLIPPED>(&mut self.hsla_cache, &quads[..split]);
            } else {
                run.quads_slice_with::<0>(&mut self.hsla_cache, &quads[..split]);
            }
            let mut result = if split == quads.len() {
                run.flush_final(writer, state)
            } else {
                run.flush(writer, state)
            };
            if result.is_ok() {
                run.swap_extras(&mut self.uber_extras);
                result = self.draw_clip_group(
                    scene,
                    frame,
                    0..1,
                    writer,
                    (viewport_size, origin),
                    state,
                    surface_textures,
                    owned_textures,
                    pipelines,
                    clips,
                );
                run.swap_extras(&mut self.uber_extras);
            }
            if result.is_ok() && split < quads.len() {
                if state.clipped {
                    run.quads_slice_with::<FLAG_CLIPPED>(&mut self.hsla_cache, &quads[split..]);
                } else {
                    run.quads_slice_with::<0>(&mut self.hsla_cache, &quads[split..]);
                }
                result = run.flush_final(writer, state);
            }
            self.uber_extras = run.finish(writer);
            return result;
        }

        let pass_uniforms = PassUniforms::for_pass(viewport_size, origin);
        let mut path_tile_cursor = 0;
        let mut result: Result<()> = Ok(());
        for batch in scene.batches_with_groups() {
            let batch = match batch {
                SceneBatch::Group(index) => {
                    if let Some(Some(target)) = group_targets.get(index) {
                        if let Err(err) = run.flush(writer, state) {
                            result = Err(err);
                            break;
                        }
                        state.uniforms(&pass_uniforms);
                        match pipelines.groups(self.shared) {
                            Ok(group_pipelines) => {
                                self.draw_group(group_pipelines, target, state);
                                owned_textures.push(target.texture.clone());
                                if let Some(mask) = &target.mask {
                                    owned_textures.push(mask.clone());
                                }
                            }
                            Err(err) => {
                                result = Err(err);
                                break;
                            }
                        }
                    }
                    continue;
                }
                SceneBatch::Primitives(batch) => batch,
            };
            match batch {
                PrimitiveBatch::Shadows(range) => {
                    for shadow in &scene.shadows[range] {
                        run.shadow(shadow, &mut self.hsla_cache);
                    }
                }
                PrimitiveBatch::Quads(range) => {
                    let start = if skip_first_quad && range.start == 0 {
                        1.min(range.end)
                    } else {
                        range.start
                    };
                    for quad in &scene.quads[start..range.end] {
                        run.quad(quad, &mut self.hsla_cache);
                    }
                }
                PrimitiveBatch::Paths(range) => {
                    if let Err(err) = run.flush(writer, state) {
                        result = Err(err);
                        break;
                    }
                    state.uniforms(&pass_uniforms);
                    let tiles_start = path_tile_cursor;
                    path_tile_cursor += scene.paths[range]
                        .iter()
                        .map(PaintedPath::tile_count)
                        .sum::<usize>();
                    if let Err(err) = self.draw_path_tiles(
                        pipelines,
                        tiles_start..path_tile_cursor,
                        instance_bindings,
                        state,
                    ) {
                        result = Err(err);
                        break;
                    }
                }
                PrimitiveBatch::Underlines(range) => {
                    for line in &scene.underlines[range] {
                        run.underline(line, &mut self.hsla_cache);
                    }
                }
                PrimitiveBatch::MonochromeSprites { texture_id, range } => {
                    match run.texture(
                        self,
                        writer,
                        state,
                        owned_textures,
                        TextureKey::Atlas(texture_id),
                    ) {
                        Ok(Some(tex_slot)) => {
                            for sprite in &scene.monochrome_sprites[range] {
                                run.mono(sprite, tex_slot, &mut self.hsla_cache);
                            }
                        }
                        Ok(None) => {}
                        Err(err) => {
                            result = Err(err);
                            break;
                        }
                    }
                }
                PrimitiveBatch::PolychromeSprites { texture_id, range } => {
                    if let Some(frame) = crate::fast::rounded_clip::group(scene, texture_id) {
                        if let Err(err) = run.flush(writer, state) {
                            result = Err(err);
                            break;
                        }
                        run.swap_extras(&mut self.uber_extras);
                        let drawn = self.draw_clip_group(
                            scene,
                            frame,
                            range,
                            writer,
                            (viewport_size, origin),
                            state,
                            surface_textures,
                            owned_textures,
                            pipelines,
                            clips,
                        );
                        run.swap_extras(&mut self.uber_extras);
                        if let Err(err) = drawn {
                            result = Err(err);
                            break;
                        }
                        self.fast_layers.note_composited(scene);
                    } else if let Some((layer, _)) =
                        gpui::decode_layer_tile(texture_id, gpui::TileId(0))
                    {
                        let runs: SmallVec<[(gpui::TileCoord, Range<usize>); 8]> =
                            self.fast_layers.tile_runs(range).collect();
                        for (tile, tiles) in runs {
                            match run.texture(
                                self,
                                writer,
                                state,
                                owned_textures,
                                TextureKey::Tile(layer, tile),
                            ) {
                                Ok(Some(tex_slot)) => {
                                    for sprite in &scene.polychrome_sprites[tiles] {
                                        run.poly(sprite, tex_slot);
                                    }
                                }
                                Ok(None) => {}
                                Err(err) => {
                                    result = Err(err);
                                    break;
                                }
                            }
                        }
                        if result.is_err() {
                            break;
                        }
                    } else {
                        match run.texture(
                            self,
                            writer,
                            state,
                            owned_textures,
                            TextureKey::Atlas(texture_id),
                        ) {
                            Ok(Some(tex_slot)) => {
                                for sprite in &scene.polychrome_sprites[range] {
                                    run.poly(sprite, tex_slot);
                                }
                            }
                            Ok(None) => {}
                            Err(err) => {
                                result = Err(err);
                                break;
                            }
                        }
                    }
                }
                PrimitiveBatch::Surfaces(range) => {
                    if let Err(err) = run.flush(writer, state) {
                        result = Err(err);
                        break;
                    }
                    state.uniforms(&pass_uniforms);
                    if let Err(err) = self.draw_surfaces(
                        pipelines,
                        &scene.surfaces[range.clone()],
                        range.start,
                        instance_bindings,
                        state,
                        surface_textures,
                    ) {
                        result = Err(err);
                        break;
                    }
                }
                PrimitiveBatch::NativeViews(range) => {
                    if let Err(err) = run.flush(writer, state) {
                        result = Err(err);
                        break;
                    }
                    state.uniforms(&pass_uniforms);
                    if let Err(err) =
                        self.draw_native_views(pipelines, range, instance_bindings, state)
                    {
                        result = Err(err);
                        break;
                    }
                }
                PrimitiveBatch::SubpixelSprites { .. } => unreachable!(),
            }
        }
        if result.is_ok() {
            result = run.flush_final(writer, state);
        }
        self.uber_extras = run.finish(writer);
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_clip_group(
        &mut self,
        scene: &Scene,
        frame: &gpui::LayerFrame,
        range: Range<usize>,
        writer: &mut InstanceBufferWriter,
        pass: (Size<DevicePixels>, [f32; 2]),
        state: &mut EncoderState<'_>,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        owned_textures: &mut SmallVec<[Retained<ProtocolObject<dyn MTLTexture>>; 4]>,
        pipelines: &Pipelines,
        clips: &mut SmallVec<[crate::fast::rounded_clip::Clip; 4]>,
    ) -> Result<()> {
        let child = frame.content.scene().context("rounded clip content")?;
        let radii = crate::fast::rounded_clip::vertical_radii(child)?;
        let prev_clipped = state.clipped;
        state.clipped = true;
        for sprite in &scene.polychrome_sprites[range] {
            let base_clips_len = clips.len();
            clips.push(crate::fast::rounded_clip::Clip::new(sprite, radii));
            let mut leaf = child;
            while leaf.quads.is_empty()
                && leaf.shadows.is_empty()
                && leaf.underlines.is_empty()
                && leaf.monochrome_sprites.is_empty()
                && leaf.subpixel_sprites.is_empty()
                && leaf.paths.is_empty()
                && leaf.surfaces.is_empty()
                && leaf.native_views.is_empty()
                && leaf.groups.is_empty()
                && leaf.polychrome_sprites.len() == 1
                && let Some(next_frame) = crate::fast::rounded_clip::group(
                    leaf,
                    leaf.polychrome_sprites[0].tile.texture_id,
                )
                && let Some(next_child) = next_frame.content.scene()
            {
                let next_radii = match crate::fast::rounded_clip::vertical_radii(next_child) {
                    Ok(radii) => radii,
                    Err(err) => {
                        clips.truncate(base_clips_len);
                        state.clipped = prev_clipped;
                        return Err(err);
                    }
                };
                clips.push(crate::fast::rounded_clip::Clip::new(
                    &leaf.polychrome_sprites[0],
                    next_radii,
                ));
                leaf = next_child;
            }
            let leaf_bindings = match write_instances(leaf, writer, &mut self.hsla_cache) {
                Ok(bindings) => bindings,
                Err(err) => {
                    clips.truncate(base_clips_len);
                    state.clipped = prev_clipped;
                    return Err(err);
                }
            };
            let key = leaf as *const Scene as usize;
            let leaf_groups = self
                .fast_clip_groups
                .iter()
                .find(|(scene, _)| *scene == key)
                .map(|(_, targets)| targets.clone());
            let leaf_groups = leaf_groups.as_deref().map_or(&[][..], Vec::as_slice);
            if let Err(err) = crate::fast::rounded_clip::bind(state.encoder, clips, writer) {
                clips.truncate(base_clips_len);
                state.clipped = prev_clipped;
                return Err(err);
            }
            let drawn = self.encode_batches(
                leaf,
                &leaf_bindings,
                writer,
                pass,
                state,
                leaf_groups,
                surface_textures,
                owned_textures,
                pipelines,
                clips,
                false,
            );
            clips.truncate(base_clips_len);
            if let Err(err) = drawn {
                state.clipped = prev_clipped;
                return Err(err);
            }
        }
        state.clipped = prev_clipped;
        if !clips.is_empty() {
            crate::fast::rounded_clip::bind(state.encoder, clips, writer)?;
        }
        Ok(())
    }

    #[inline(always)]
    pub(super) fn fold_pass_clear(
        &mut self,
        scene: &Scene,
        viewport_size: Size<DevicePixels>,
        origin: [f32; 2],
        is_mask: bool,
        fallback_clear: MTLClearColor,
    ) -> (MTLClearColor, bool) {
        if let Some([r, g, b, a]) = fold_clear_background(
            scene,
            viewport_size,
            origin,
            false,
            is_mask,
            &mut self.hsla_cache,
        ) {
            (
                MTLClearColor {
                    red: r,
                    green: g,
                    blue: b,
                    alpha: a,
                },
                true,
            )
        } else {
            (fallback_clear, false)
        }
    }
}
