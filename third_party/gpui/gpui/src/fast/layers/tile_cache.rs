use std::ops::Range;

use collections::{FxHashMap, FxHashSet};

use crate::{
    AtlasTextureId, LayerFrame, LayerKey, PolychromeSprite, Scene, SceneLayers, TileCoord, TileId,
    decode_layer_tile,
};

const DEFAULT_BUDGET_BYTES: u64 = 64 * 1024 * 1024;
const LAYER_KEEP_FRAMES: u64 = 120;
const POOL_LIMIT: usize = 2;
const ROUNDED_CLIP_TEXTURE_BASE: u32 = 0xF100_0000;
const ROUNDED_CLIP_KEY_OFFSET: u32 = 0xF000_0000;

#[doc(hidden)]
pub trait LayerTileTexture {
    fn tile_size(&self) -> u32;
}

struct Tile<T> {
    generation: u64,
    tile_size: u32,
    valid: bool,
    last_used: u64,
    texture: Option<T>,
}

struct SeenLayer {
    generation: u64,
    last_frame: u64,
}

fn tile_bytes(tile_size: u32) -> u64 {
    tile_size as u64 * tile_size as u64 * 4
}

#[doc(hidden)]
pub struct LayerTileCache<T> {
    tiles: FxHashMap<(LayerKey, TileCoord), Tile<T>>,
    layers: FxHashMap<LayerKey, SeenLayer>,
    pool: Vec<T>,
    planned: FxHashSet<(usize, TileCoord)>,
    indices: FxHashMap<LayerKey, usize>,
    dirty: FxHashSet<TileCoord>,
    frame: u64,
    composition_start: Option<u64>,
    budget_bytes: u64,
}

impl<T> Default for LayerTileCache<T> {
    fn default() -> Self {
        Self {
            tiles: FxHashMap::default(),
            layers: FxHashMap::default(),
            pool: Vec::new(),
            planned: FxHashSet::default(),
            indices: FxHashMap::default(),
            dirty: FxHashSet::default(),
            frame: 0,
            composition_start: None,
            budget_bytes: DEFAULT_BUDGET_BYTES,
        }
    }
}

impl<T: LayerTileTexture> LayerTileCache<T> {
    pub fn texture(&self, layer: LayerKey, tile: TileCoord) -> Option<&T> {
        self.tiles
            .get(&(layer, tile))
            .filter(|tile| tile.valid)
            .and_then(|tile| tile.texture.as_ref())
    }

    pub fn has_layers(&self) -> bool {
        !self.layers.is_empty() || !self.tiles.is_empty()
    }

    pub fn holds(&self, layer: LayerKey, tile: TileCoord) -> bool {
        self.tiles
            .get(&(layer, tile))
            .is_some_and(|tile| tile.valid)
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty() && self.layers.is_empty() && self.pool.is_empty()
    }

    pub fn begin_composition(&mut self) {
        self.composition_start = Some(self.frame + 1);
    }

    pub fn begin_frame(
        &mut self,
        layers: &SceneLayers,
        composited: impl Iterator<Item = (LayerKey, TileCoord)>,
        assert_layer_present: bool,
    ) -> Vec<(usize, TileCoord)> {
        self.frame += 1;
        let frame = self.frame;
        let planned = &mut self.planned;
        planned.clear();

        for layer in &layers.frames {
            let seen = self.layers.entry(layer.key).or_insert(SeenLayer {
                generation: layer.generation.wrapping_sub(2),
                last_frame: frame,
            });
            seen.last_frame = frame;
            if seen.generation == layer.generation {
                continue;
            }
            let previous = seen.generation;
            let consecutive = previous.wrapping_add(1) == layer.generation;
            seen.generation = layer.generation;
            let dirty = &mut self.dirty;
            dirty.clear();
            dirty.extend(layer.dirty_tiles.iter().copied());
            for ((key, coord), tile) in &mut self.tiles {
                if *key != layer.key {
                    continue;
                }
                if consecutive
                    && tile.valid
                    && tile.generation == previous
                    && tile.tile_size == layer.tile_size
                    && !dirty.contains(coord)
                {
                    tile.generation = layer.generation;
                } else {
                    tile.valid = false;
                }
            }
        }

        let indices = &mut self.indices;
        indices.clear();
        for (index, layer) in layers.frames.iter().enumerate() {
            indices.insert(layer.key, index);
        }
        for (key, coord) in composited {
            let Some(&index) = indices.get(&key) else {
                debug_assert!(
                    !assert_layer_present,
                    "a composited layer tile has no layer frame"
                );
                continue;
            };
            let layer = &layers.frames[index];
            match self.tiles.get_mut(&(key, coord)) {
                Some(tile)
                    if tile.valid
                        && tile.generation == layer.generation
                        && tile.tile_size == layer.tile_size =>
                {
                    tile.last_used = frame;
                }
                _ => {
                    planned.insert((index, coord));
                }
            }
        }

        let mut planned: Vec<(usize, TileCoord)> = planned.drain().collect();
        planned.sort_unstable();
        for &(index, coord) in &planned {
            let layer = &layers.frames[index];
            let tile = self.tiles.entry((layer.key, coord)).or_insert(Tile {
                generation: layer.generation,
                tile_size: layer.tile_size,
                valid: false,
                last_used: frame,
                texture: None,
            });
            tile.generation = layer.generation;
            tile.tile_size = layer.tile_size;
            tile.valid = true;
            tile.last_used = frame;
        }

        self.drop_unseen_layers();
        planned
    }

    fn drop_unseen_layers(&mut self) {
        let frame = self.frame;
        let count = self.layers.len();
        self.layers
            .retain(|_, seen| seen.last_frame + LAYER_KEEP_FRAMES >= frame);
        if self.layers.len() != count {
            self.tiles.retain(|(key, _), tile| {
                if self.layers.contains_key(key) {
                    return true;
                }
                if self.pool.len() < POOL_LIMIT
                    && let Some(texture) = tile.texture.take()
                {
                    self.pool.push(texture);
                }
                false
            });
        }
    }

    pub fn evict_to_budget(&mut self, budget_bytes: u64) {
        let mut bytes: u64 = self
            .tiles
            .values()
            .filter(|tile| tile.valid || tile.texture.is_some())
            .map(|tile| tile_bytes(tile.tile_size))
            .sum::<u64>()
            + self
                .pool
                .iter()
                .map(|texture| tile_bytes(texture.tile_size()))
                .sum::<u64>();
        while bytes > budget_bytes
            && let Some(texture) = self.pool.pop()
        {
            bytes -= tile_bytes(texture.tile_size());
        }
        if bytes <= budget_bytes {
            return;
        }
        let protected_from = self.composition_start.unwrap_or(self.frame);
        let mut candidates: Vec<(u64, LayerKey, TileCoord)> = self
            .tiles
            .iter()
            .filter(|(_, tile)| tile.last_used < protected_from)
            .map(|((key, coord), tile)| (tile.last_used, *key, *coord))
            .collect();
        candidates.sort_by_key(|&(last_used, key, coord)| (last_used, key.0, coord));
        for (_, key, coord) in candidates {
            if bytes <= budget_bytes {
                break;
            }
            if let Some(tile) = self.tiles.remove(&(key, coord))
                && (tile.valid || tile.texture.is_some())
            {
                bytes -= tile_bytes(tile.tile_size);
            }
        }
    }

    pub fn clear(&mut self) {
        self.tiles.clear();
        self.layers.clear();
        self.pool.clear();
    }

    pub fn prepare<E>(
        &mut self,
        layers: &SceneLayers,
        planned: &[(usize, TileCoord)],
        mut create: impl FnMut(u32) -> Result<Option<T>, E>,
    ) -> Result<(), E> {
        self.evict_to_budget(self.budget_bytes);
        for &(index, coord) in planned {
            let layer = &layers.frames[index];
            let Some(tile) = self.tiles.get_mut(&(layer.key, coord)) else {
                continue;
            };
            if tile
                .texture
                .as_ref()
                .is_some_and(|texture| texture.tile_size() == tile.tile_size)
            {
                continue;
            }
            let size = tile.tile_size;
            tile.texture = match self
                .pool
                .iter()
                .position(|texture| texture.tile_size() == size)
            {
                Some(position) => Some(self.pool.swap_remove(position)),
                None => create(size)?,
            };
        }
        Ok(())
    }
}

#[doc(hidden)]
pub fn rounded_clip_group(scene: &Scene, texture: AtlasTextureId) -> Option<&LayerFrame> {
    if texture.index < ROUNDED_CLIP_TEXTURE_BASE {
        return None;
    }
    let key = texture.index - ROUNDED_CLIP_KEY_OFFSET;
    scene
        .layers
        .frames
        .iter()
        .find(|frame| frame.key.0 == key && frame.tile_size == 0)
}

enum TileIter<A, B> {
    Left(A),
    Right(B),
}

impl<A, B, Item> Iterator for TileIter<A, B>
where
    A: Iterator<Item = Item>,
    B: Iterator<Item = Item>,
{
    type Item = Item;

    fn next(&mut self) -> Option<Item> {
        match self {
            Self::Left(iter) => iter.next(),
            Self::Right(iter) => iter.next(),
        }
    }
}

#[doc(hidden)]
pub fn direct_layer_tiles(scene: &Scene) -> impl Iterator<Item = (LayerKey, TileCoord)> + '_ {
    let has_layers = !scene.layers.frames.is_empty();
    scene
        .polychrome_sprites
        .iter()
        .take_while(move |_| has_layers)
        .filter_map(|sprite| decode_layer_tile(sprite.tile.texture_id, sprite.tile.tile_id))
}

#[doc(hidden)]
pub fn composited_layer_tiles(scene: &Scene) -> impl Iterator<Item = (LayerKey, TileCoord)> + '_ {
    let direct = direct_layer_tiles(scene);
    if !scene
        .polychrome_sprites
        .iter()
        .any(|sprite| rounded_clip_group(scene, sprite.tile.texture_id).is_some())
    {
        return TileIter::Left(direct);
    }
    let mut tiles: Vec<_> = direct.collect();
    for sprite in &scene.polychrome_sprites {
        if let Some(child) = rounded_clip_group(scene, sprite.tile.texture_id)
            .and_then(|frame| frame.content.scene())
        {
            tiles.extend(composited_layer_tiles(child));
        }
    }
    TileIter::Right(tiles.into_iter())
}

#[doc(hidden)]
pub fn is_layer_texture(texture: AtlasTextureId) -> bool {
    decode_layer_tile(texture, TileId(0)).is_some()
}

#[doc(hidden)]
pub fn layer_tile_runs(
    sprites: &[PolychromeSprite],
    range: Range<usize>,
) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut start = range.start;
    std::iter::from_fn(move || {
        if start >= range.end {
            return None;
        }
        let tile = sprites[start].tile.tile_id;
        let end = (start..range.end)
            .find(|&index| sprites[index].tile.tile_id != tile)
            .unwrap_or(range.end);
        let run = start..end;
        start = end;
        Some(run)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestTexture(u32);

    impl LayerTileTexture for TestTexture {
        fn tile_size(&self) -> u32 {
            self.0
        }
    }

    const SIDE: u32 = 16;

    fn layers(key: LayerKey) -> SceneLayers {
        SceneLayers {
            frames: vec![LayerFrame {
                key,
                generation: 1,
                background: crate::rgba(0x336699ff),
                tile_size: SIDE,
                content: Scene::default().into(),
                dirty_tiles: Vec::new(),
            }],
        }
    }

    fn create(size: u32) -> Result<Option<TestTexture>, ()> {
        Ok(Some(TestTexture(size)))
    }

    #[test]
    fn a_child_scene_tile_survives_its_parents_eviction_within_one_composition() {
        let mut cache = LayerTileCache::<TestTexture>::default();
        let tile = TileCoord { x: 0, y: 0 };
        let (child_key, parent_key) = (LayerKey(1), LayerKey(2));
        let (child, parent) = (layers(child_key), layers(parent_key));

        cache.begin_composition();
        let planned = cache.begin_frame(&child, std::iter::once((child_key, tile)), true);
        cache.prepare(&child, &planned, create).unwrap();
        let planned = cache.begin_frame(&parent, std::iter::once((parent_key, tile)), true);
        cache.evict_to_budget(tile_bytes(SIDE));
        cache.prepare(&parent, &planned, create).unwrap();
        assert!(
            cache.texture(child_key, tile).is_some(),
            "the child scene's tile is still composited this frame"
        );
        assert!(cache.texture(parent_key, tile).is_some());

        cache.begin_composition();
        cache.begin_frame(&parent, std::iter::once((parent_key, tile)), true);
        cache.evict_to_budget(tile_bytes(SIDE));
        assert!(
            !cache.holds(child_key, tile),
            "a later composition that no longer shows the child tile evicts it"
        );
        assert!(cache.holds(parent_key, tile));
    }
}
