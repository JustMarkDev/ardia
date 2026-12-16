#include <metal_stdlib>
#include <simd/simd.h>

using namespace metal;

constant bool HAS_ROUNDED_CLIPS [[function_constant(0)]];

enum UberKind : uint {
  Solid = 0u,
  RoundedSolid = 1u,
  Shape = 2u,
  ShadowKind = 3u,
  Wave = 4u,
  Mono = 5u,
  Poly = 6u,
  RoundedBorder = 7u,
};

struct PassUniforms {
  float2 inv_viewport;
  float2 pass_origin;
  float2 inv_tex_sizes[9];
  uint extra_base;
  uint pad;
};

struct Fill {
  float4 first;
  float4 second;
  float angle;
  float start;
  float end;
  uint flags;
};

struct GpuPathPaint {
  Bounds_ScaledPixels bounds;
  ContentMask_ScaledPixels content_mask;
  Fill color;
  uint even_odd;
  uint pad[3];
};

struct UberQuad {
  Bounds_ScaledPixels bounds;
  Bounds_ScaledPixels mask;
  float4 color;
  uint kind_flags;
  uint aux0;
  uint aux1;
  uint aux2;
};

struct ShapeExtra {
  Corners_ScaledPixels radii;
  Edges_ScaledPixels border_widths;
  float4 border_color;
  uint fill_slot;
  uint pad[3];
};

struct FillExtra {
  Fill fill;
  uint pad[4];
};

struct ShadowExtra {
  Bounds_ScaledPixels shape_bounds;
  Corners_ScaledPixels shape_radii;
  Corners_ScaledPixels corner_radii;
  float blur_radius;
  uint pad[3];
};

struct TransformExtra {
  TransformationMatrix transform;
  uint pad[10];
};

struct RadiiExtra {
  Corners_ScaledPixels radii;
  uint pad[12];
};

union UberSlot {
  UberQuad quad;
  ShapeExtra shape;
  FillExtra fill;
  ShadowExtra shadow;
  TransformExtra transform;
  RadiiExtra radii;
};

static_assert(sizeof(PassUniforms) == 96, "PassUniforms stride");
static_assert(sizeof(UberQuad) == 64, "UberQuad stride");
static_assert(sizeof(ShapeExtra) == 64, "ShapeExtra stride");
static_assert(sizeof(FillExtra) == 64, "FillExtra stride");
static_assert(sizeof(ShadowExtra) == 64, "ShadowExtra stride");
static_assert(sizeof(TransformExtra) == 64, "TransformExtra stride");
static_assert(sizeof(RadiiExtra) == 64, "RadiiExtra stride");
static_assert(sizeof(UberSlot) == 64, "UberSlot stride");
static_assert(sizeof(Fill) == 48, "Fill stride");
static_assert(sizeof(GpuPathPaint) == 96, "GpuPathPaint stride");

float3 srgb_to_linear(float3 color);
float3 linear_to_srgb(float3 color);
float4 srgb_to_oklab(float4 color);
float4 oklab_to_srgb(float4 color);
float4 to_device_position_impl(float2 position, constant PassUniforms *pass);
float4 to_device_position_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                                      TransformationMatrix transformation,
                                      constant PassUniforms *pass);
float4 distance_from_clip_rect_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                                           Bounds_ScaledPixels clip_bounds,
                                           TransformationMatrix transformation);

struct ClippedVertex {
  float2 position;
  float2 unit_vertex;
};

ClippedVertex clip_to_mask(float2 unit_vertex, Bounds_ScaledPixels bounds,
                           Bounds_ScaledPixels mask);
float corner_dash_velocity(float dv1, float dv2);
float dash_alpha(float t, float period, float length, float dash_velocity,
                 float antialias_threshold);
float quarter_ellipse_sdf(float2 point, float2 radii);
float pick_corner_radius(float2 center_to_point, Corners_ScaledPixels corner_radii);
float quad_sdf(float2 point, Bounds_ScaledPixels bounds,
               Corners_ScaledPixels corner_radii);
float quad_sdf_impl(float2 center_to_point, float corner_radius);
float continuous_corner_sdf(float2 corner_center_to_point, float corner_radius);
float4 over(float4 below, float4 above);

struct PreparedBackground {
  float4 color0 [[flat]];
  float4 color1 [[flat]];
  uint tag [[flat]];
};

PreparedBackground prepare_background(Fill background);
float dither_offset(float2 position);
float4 background_color(PreparedBackground prepared, Fill background,
                        Bounds_ScaledPixels bounds, float2 position);
bool has_rounded_corners(Corners_ScaledPixels corner_radii);

struct UberInput {
  float4 position [[position]];
  uint instance [[flat]];
  uint kind_flags [[flat]];
  uint extra_base [[flat]];
  float2 pass_origin [[flat]];
  float4 color [[flat]];
  float2 tile_position;
  float4 clip_distance;
  float4 extra0 [[flat]];
  float4 extra1 [[flat]];
  float4 extra2 [[flat]];
  float4 extra3 [[flat]];
};

float4 shade_rounded_solid(UberInput input, constant UberQuad &quad) {
  float2 pos = input.position.xy + input.pass_origin;
  float2 half_size = float2(quad.bounds.size.width, quad.bounds.size.height) * 0.5;
  float2 center_to_point = pos - (float2(quad.bounds.origin.x, quad.bounds.origin.y) + half_size);
  float corner_radius = as_type<float>(quad.aux0);
  float2 ctp = fabs(center_to_point) - half_size + corner_radius;
  if (ctp.x <= -0.5 && ctp.y <= -0.5) {
    return input.color;
  }
  uint border_style = (input.kind_flags >> 8) & 3u;
  float outer_sdf = border_style == 2u
      ? continuous_corner_sdf(ctp, corner_radius)
      : quad_sdf_impl(ctp, corner_radius);
  return input.color * float4(1.0, 1.0, 1.0, saturate(0.5 - outer_sdf));
}

float4 shade_shape(UberInput input, constant UberSlot *slots, constant UberQuad &quad) {
  constant ShapeExtra &shape = slots[input.extra_base + quad.aux0].shape;
  float2 pos = input.position.xy + input.pass_origin;
  float4 background = input.color;
  if ((input.kind_flags & 1024u) != 0u) {
    Fill fill = slots[input.extra_base + shape.fill_slot].fill.fill;
    PreparedBackground prepared = {input.color, input.extra0, fill.flags & 255u};
    background = background_color(prepared, fill, quad.bounds, pos);
  }
  uint border_style = (input.kind_flags >> 8) & 3u;
  bool unrounded = !has_rounded_corners(shape.radii);

  float2 size = float2(quad.bounds.size.width, quad.bounds.size.height);
  float2 half_size = size * 0.5;
  float2 point = pos - float2(quad.bounds.origin.x, quad.bounds.origin.y);
  float2 center_to_point = point - half_size;

  const float antialias_threshold = 0.5;
  float corner_radius = pick_corner_radius(center_to_point, shape.radii);

  float2 border = float2(
    center_to_point.x < 0.0 ? shape.border_widths.left : shape.border_widths.right,
    center_to_point.y < 0.0 ? shape.border_widths.top : shape.border_widths.bottom
  );

  float2 reduced_border = float2(
    border.x == 0.0 ? -antialias_threshold : border.x,
    border.y == 0.0 ? -antialias_threshold : border.y);

  float2 corner_to_point = fabs(center_to_point) - half_size;
  float2 corner_center_to_point = corner_to_point + corner_radius;
  bool is_near_rounded_corner =
    corner_center_to_point.x >= 0.0 &&
    corner_center_to_point.y >= 0.0;

  float2 straight_border_inner_corner_to_point = corner_to_point + reduced_border;
  bool is_beyond_inner_straight_border =
    straight_border_inner_corner_to_point.x > 0.0 ||
    straight_border_inner_corner_to_point.y > 0.0;

  bool is_within_inner_straight_border =
    straight_border_inner_corner_to_point.x < -antialias_threshold &&
    straight_border_inner_corner_to_point.y < -antialias_threshold;

  if (is_within_inner_straight_border && !is_near_rounded_corner) {
    return background;
  }

  float outer_sdf = border_style == 2u
      ? continuous_corner_sdf(corner_center_to_point, corner_radius)
      : quad_sdf_impl(corner_center_to_point, corner_radius);

  float inner_sdf = 0.0;
  if (corner_center_to_point.x <= 0.0 || corner_center_to_point.y <= 0.0) {
    inner_sdf = -max(straight_border_inner_corner_to_point.x,
                     straight_border_inner_corner_to_point.y);
  } else if (is_beyond_inner_straight_border) {
    inner_sdf = -1.0;
  } else if (border_style == 2u) {
    float width = dot(reduced_border, corner_center_to_point) /
                  (corner_center_to_point.x + corner_center_to_point.y);
    inner_sdf = -(outer_sdf + width);
  } else if (reduced_border.x == reduced_border.y) {
    inner_sdf = -(outer_sdf + reduced_border.x);
  } else {
    float2 ellipse_radii = max(float2(0.0), float2(corner_radius) - reduced_border);
    inner_sdf = quarter_ellipse_sdf(corner_center_to_point, ellipse_radii);
  }

  float border_sdf = max(inner_sdf, outer_sdf);
  float4 color = background;
  if (border_sdf < antialias_threshold) {
    float4 border_color = shape.border_color;

    if (border_style == 1u) {
      float t = 0.0;
      float max_t = 0.0;
      const float dash_length_per_width = 2.0;
      const float dash_gap_per_width = 1.0;
      const float dash_period_per_width = dash_length_per_width + dash_gap_per_width;
      float dash_velocity = 0.0;
      const float dv_numerator = 1.0 / dash_period_per_width;

      if (unrounded) {
        bool is_horizontal = corner_center_to_point.x < corner_center_to_point.y;
        float2 dashed_border = float2(
          fmax(shape.border_widths.bottom, shape.border_widths.top),
          fmax(shape.border_widths.right, shape.border_widths.left));
        float border_width = is_horizontal ? dashed_border.x : dashed_border.y;
        dash_velocity = dv_numerator / border_width;
        t = (is_horizontal ? point.x : point.y) * dash_velocity;
        max_t = (is_horizontal ? size.x : size.y) * dash_velocity;
      } else {
        float r_tr = shape.radii.top_right;
        float r_br = shape.radii.bottom_right;
        float r_bl = shape.radii.bottom_left;
        float r_tl = shape.radii.top_left;

        float w_t = shape.border_widths.top;
        float w_r = shape.border_widths.right;
        float w_b = shape.border_widths.bottom;
        float w_l = shape.border_widths.left;

        float dv_t = w_t <= 0.0 ? 0.0 : dv_numerator / w_t;
        float dv_r = w_r <= 0.0 ? 0.0 : dv_numerator / w_r;
        float dv_b = w_b <= 0.0 ? 0.0 : dv_numerator / w_b;
        float dv_l = w_l <= 0.0 ? 0.0 : dv_numerator / w_l;

        float s_t = (size.x - r_tl - r_tr) * dv_t;
        float s_r = (size.y - r_tr - r_br) * dv_r;
        float s_b = (size.x - r_br - r_bl) * dv_b;
        float s_l = (size.y - r_bl - r_tl) * dv_l;

        float corner_dash_velocity_tr = corner_dash_velocity(dv_t, dv_r);
        float corner_dash_velocity_br = corner_dash_velocity(dv_b, dv_r);
        float corner_dash_velocity_bl = corner_dash_velocity(dv_b, dv_l);
        float corner_dash_velocity_tl = corner_dash_velocity(dv_t, dv_l);

        float c_tr = r_tr * (M_PI_F / 2.0) * corner_dash_velocity_tr;
        float c_br = r_br * (M_PI_F / 2.0) * corner_dash_velocity_br;
        float c_bl = r_bl * (M_PI_F / 2.0) * corner_dash_velocity_bl;
        float c_tl = r_tl * (M_PI_F / 2.0) * corner_dash_velocity_tl;

        float upto_tr = s_t;
        float upto_r = upto_tr + c_tr;
        float upto_br = upto_r + s_r;
        float upto_b = upto_br + c_br;
        float upto_bl = upto_b + s_b;
        float upto_l = upto_bl + c_bl;
        float upto_tl = upto_l + s_l;
        max_t = upto_tl + c_tl;

        if (is_near_rounded_corner) {
          float angle = atan2(corner_center_to_point.y, corner_center_to_point.x);
          float corner_t = angle * corner_radius;

          if (center_to_point.x >= 0.0) {
            if (center_to_point.y < 0.0) {
              dash_velocity = corner_dash_velocity_tr;
              t = upto_r - corner_t * dash_velocity;
            } else {
              dash_velocity = corner_dash_velocity_br;
              t = upto_br + corner_t * dash_velocity;
            }
          } else {
            if (center_to_point.y >= 0.0) {
              dash_velocity = corner_dash_velocity_bl;
              t = upto_l - corner_t * dash_velocity;
            } else {
              dash_velocity = corner_dash_velocity_tl;
              t = upto_tl + corner_t * dash_velocity;
            }
          }
        } else {
          bool is_horizontal = corner_center_to_point.x < corner_center_to_point.y;
          if (is_horizontal) {
            if (center_to_point.y < 0.0) {
              dash_velocity = dv_t;
              t = (point.x - r_tl) * dash_velocity;
            } else {
              dash_velocity = dv_b;
              t = upto_bl - (point.x - r_bl) * dash_velocity;
            }
          } else {
            if (center_to_point.x < 0.0) {
              dash_velocity = dv_l;
              t = upto_tl - (point.y - r_tl) * dash_velocity;
            } else {
              dash_velocity = dv_r;
              t = upto_r + (point.y - r_tr) * dash_velocity;
            }
          }
        }
      }

      float dash_length = dash_length_per_width / dash_period_per_width;
      max_t -= unrounded ? dash_length : 0.0;
      if (max_t >= 1.0) {
        float dash_count = floor(max_t);
        float dash_period = max_t / dash_count;
        border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity,
                                     antialias_threshold);
      } else if (unrounded) {
        float dash_gap = max_t - dash_length;
        if (dash_gap > 0.0) {
          float dash_period = dash_length + dash_gap;
          border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity,
                                       antialias_threshold);
        }
      }
    }

    border_color.a *= saturate(antialias_threshold - inner_sdf);
    color = over(background, border_color);
  }

  return color * float4(1.0, 1.0, 1.0, saturate(antialias_threshold - outer_sdf));
}

float corner_dash_velocity(float dv1, float dv2) {
  if (dv1 == 0.0) {
    return dv2;
  } else if (dv2 == 0.0) {
    return dv1;
  } else {
    return min(dv1, dv2);
  }
}

float dash_alpha(
    float t, float period, float length, float dash_velocity,
    float antialias_threshold) {
  float half_period = period * 0.5;
  float half_length = length * 0.5;
  float centered = fmod(t + half_period - half_length, period) - half_period;
  float signed_distance = abs(centered) - half_length;
  return saturate(antialias_threshold - signed_distance / dash_velocity);
}

float quarter_ellipse_sdf(float2 point, float2 radii) {
  float2 circle_vec = point / radii;
  float unit_circle_sdf = length(circle_vec) - 1.0;
  return unit_circle_sdf * (radii.x + radii.y) * -0.5;
}

struct PreparedBlurredRoundedRect {
  float4 shape;
  float4 r1;
  float4 exponent;
  float4 scale;
};

float erf7(float x) {
  x = clamp(x, -10., 10.) * (2. / sqrt(M_PI_F));
  float xx = x * x;
  x = x + (0.24295 + (0.03395 + 0.0104 * xx) * xx) * (x * xx);
  return x / sqrt(1. + x * x);
}

PreparedBlurredRoundedRect prepare_blurred_rounded_rect(float2 size, Corners_ScaledPixels corner_radii, float sigma) {
  float s = max(sigma * sqrt(2.), 1e-6);
  float s_inv = 1. / s;
  float min_edge = min(size.x, size.y);
  float r_max = 0.5 * min_edge;
  float4 radii = float4(corner_radii.top_left, corner_radii.top_right,
                        corner_radii.bottom_right, corner_radii.bottom_left);
  float4 r0 = min(sqrt(radii * radii + 1.15 * 1.15 * s * s), r_max);
  float4 r1 = min(sqrt(radii * radii + 4. * s * s), r_max);

  float2 half_extent = 0.5 * s_inv * size;
  float delta = 1.25 * s * (exp(-half_extent.x * half_extent.x) - exp(-half_extent.y * half_extent.y));
  float2 adjusted_size = float2(size.x + min(delta, 0.), size.y - max(delta, 0.));
  float4 peak = s_inv * 0.5 * (max(adjusted_size.x, adjusted_size.y) - 0.5 * radii);

  PreparedBlurredRoundedRect output;
  output.shape = float4(0.5 * adjusted_size, s_inv, min_edge);
  output.r1 = r1;
  output.exponent = 2. * r1 / r0;
  output.scale = 0.5 * float4(erf7(peak.x), erf7(peak.y), erf7(peak.z), erf7(peak.w));
  return output;
}

float pick_corner(float2 center_to_point, float4 values) {
  Corners_ScaledPixels corners = {values.x, values.y, values.z, values.w};
  return pick_corner_radius(center_to_point, corners);
}

float blurred_rounded_rect(float2 center_to_point, PreparedBlurredRoundedRect prepared) {
  float r1 = pick_corner(center_to_point, prepared.r1);
  float exponent = pick_corner(center_to_point, prepared.exponent);
  float scale = pick_corner(center_to_point, prepared.scale);
  float s_inv = prepared.shape.z;
  float min_edge = prepared.shape.w;

  float2 p0 = abs(center_to_point) - (prepared.shape.xy - r1);
  float2 p1 = max(p0, 0.);
  float d_pos;
  if (p1.x > 0. && p1.y > 0.) {
    d_pos = pow(pow(p1.x, exponent) + pow(p1.y, exponent), 1. / exponent);
  } else {
    d_pos = p1.x + p1.y;
  }

  float d_neg = min(max(p0.x, p0.y), 0.);
  float d = d_pos + d_neg - r1;
  return scale * (erf7(s_inv * (min_edge + d)) - erf7(s_inv * d));
}

vertex UberInput uber_vertex(
    uint vertex_id [[vertex_id]], uint instance [[instance_id]],
    constant UberSlot *slots [[buffer(2)]],
    constant PassUniforms *pass [[buffer(GlobalInputIndex_ViewportSize)]]) {
  constant UberQuad &quad = slots[instance].quad;
  float2 unit = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  UberInput output = {};
  output.instance = instance;
  output.kind_flags = quad.kind_flags;
  output.extra_base = pass->extra_base;
  output.pass_origin = pass->pass_origin;
  output.color = quad.color;

  uint kind = quad.kind_flags & 7u;
  if (kind == Mono && (quad.kind_flags & 256u) != 0u) {
    TransformationMatrix transform = slots[pass->extra_base + quad.aux2].transform.transform;
    output.position = to_device_position_transformed(unit, quad.bounds, transform, pass);
    output.clip_distance = distance_from_clip_rect_transformed(unit, quad.bounds, quad.mask, transform);
  } else {
    ClippedVertex clipped = clip_to_mask(unit, quad.bounds, quad.mask);
    output.position = to_device_position_impl(clipped.position, pass);
    unit = clipped.unit_vertex;
  }

  if (kind == Mono || kind == Poly) {
    uint tex_index = (quad.kind_flags >> 4) & 15u;
    float2 tile_origin = float2(float(quad.aux0 & 0xffffu), float(quad.aux0 >> 16));
    float2 tile_size = float2(float(quad.aux1 & 0xffffu), float(quad.aux1 >> 16));
    output.tile_position = (tile_origin + unit * tile_size) * pass->inv_tex_sizes[tex_index];
  } else if (kind == ShadowKind) {
    constant ShadowExtra &shadow = slots[pass->extra_base + quad.aux1].shadow;
    if (shadow.blur_radius != 0.) {
      PreparedBlurredRoundedRect blur = prepare_blurred_rounded_rect(
          float2(shadow.shape_bounds.size.width, shadow.shape_bounds.size.height),
          shadow.shape_radii, shadow.blur_radius);
      output.extra0 = blur.shape;
      output.extra1 = blur.r1;
      output.extra2 = blur.exponent;
      output.extra3 = blur.scale;
    }
  } else if (kind == Shape && (quad.kind_flags & 1024u) != 0u) {
    constant ShapeExtra &shape = slots[pass->extra_base + quad.aux0].shape;
    PreparedBackground prepared = prepare_background(slots[pass->extra_base + shape.fill_slot].fill.fill);
    output.color = prepared.color0;
    output.extra0 = prepared.color1;
  }
  return output;
}

float shadow_knockout_offset(uint bits) {
  return float(int(bits & 0xffffu) - 32768) / SHADOW_KNOCKOUT_UNITS_PER_PIXEL;
}

float4 shade_shadow(UberInput input, constant UberSlot *slots, constant UberQuad &quad) {
  constant ShadowExtra &shadow = slots[input.extra_base + quad.aux1].shadow;
  float2 pos = input.position.xy + input.pass_origin;
  float alpha;
  if (shadow.blur_radius == 0.) {
    float distance = quad_sdf(pos, shadow.shape_bounds, shadow.shape_radii);
    alpha = saturate(0.5 - distance);
  } else {
    float2 origin = float2(shadow.shape_bounds.origin.x, shadow.shape_bounds.origin.y);
    float2 size = float2(shadow.shape_bounds.size.width, shadow.shape_bounds.size.height);
    float2 center = origin + size * 0.5;
    PreparedBlurredRoundedRect blur = {input.extra0, input.extra1,
                                       input.extra2, input.extra3};
    alpha = blurred_rounded_rect(pos - center, blur);
  }

  if ((input.kind_flags & 256u) != 0u) {
    alpha = 1. - alpha;
    float element_distance = quad_sdf(pos, quad.bounds, shadow.corner_radii);
    alpha *= saturate(0.5 - element_distance);
  } else if (quad.aux0 != 0u) {
    Bounds_ScaledPixels knocked_out = shadow.shape_bounds;
    knocked_out.origin.x -= shadow_knockout_offset(quad.aux0);
    knocked_out.origin.y -= shadow_knockout_offset(quad.aux0 >> 16);
    float knocked_out_distance = quad_sdf(pos, knocked_out, shadow.shape_radii);
    alpha *= saturate(0.5 + knocked_out_distance);
  }

  return input.color * float4(1., 1., 1., alpha);
}

float4 shade_wave(UberInput input, constant UberQuad &underline) {
  const float WAVE_FREQUENCY = 2.0;
  const float WAVE_HEIGHT_RATIO = 0.8;
  float thickness = as_type<float>(underline.aux0);
  float half_thickness = thickness * 0.5;
  float2 origin = float2(underline.bounds.origin.x, underline.bounds.origin.y);
  float2 pos = input.position.xy + input.pass_origin;

  float2 st = ((pos - origin) / underline.bounds.size.height) - float2(0., 0.5);
  float frequency = (M_PI_F * WAVE_FREQUENCY * thickness) / underline.bounds.size.height;
  float amplitude = (thickness * WAVE_HEIGHT_RATIO) / underline.bounds.size.height;

  float sine = sin(st.x * frequency) * amplitude;
  float dSine = cos(st.x * frequency) * amplitude * frequency;
  float distance = (st.y - sine) / sqrt(1. + dSine * dSine);
  float distance_in_pixels = distance * underline.bounds.size.height;
  float distance_from_top_border = distance_in_pixels - half_thickness;
  float distance_from_bottom_border = distance_in_pixels + half_thickness;
  float alpha = saturate(
      0.5 - max(-distance_from_bottom_border, distance_from_top_border));
  return input.color * float4(1., 1., 1., alpha);
}

float4 shade_sprite(UberInput input, constant UberSlot *slots, texture2d<float> atlas) {
  constexpr sampler linear_sampler(mag_filter::linear, min_filter::linear);
  uint kind = input.kind_flags & 7u;
  if (kind == Mono && (input.kind_flags & 256u) != 0u && any(input.clip_distance < float4(0.))) {
    return float4(0.);
  }
  float4 color = atlas.sample(linear_sampler, input.tile_position);
  if (kind == Mono) {
    return float4(input.color.rgb, input.color.a * color.a);
  }
  bool grayscale = (input.kind_flags & 256u) != 0u;
  if (grayscale) {
    color.rgb = 0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b;
  }
  bool uniform_radius = (input.kind_flags & 512u) != 0u;
  bool extra_radii = (input.kind_flags & 1024u) != 0u;
  if (grayscale || uniform_radius || extra_radii) {
    constant UberQuad &quad = slots[input.instance].quad;
    Corners_ScaledPixels radii = {0., 0., 0., 0.};
    if (uniform_radius) {
      float r = as_type<float>(quad.aux2);
      radii = {r, r, r, r};
    } else if (extra_radii) {
      radii = slots[input.extra_base + quad.aux2].radii.radii;
    }
    float distance = quad_sdf(input.position.xy + input.pass_origin, quad.bounds, radii);
    color.a *= input.color.a * saturate(0.5 - distance);
  } else {
    color.a *= input.color.a;
  }
  return color;
}

float4 shade_rounded_border(float2 pos, float4 bounds, float4 background,
                            float corner_radius, float border_width,
                            float4 border_color, uint border_style) {
  float2 half_size = bounds.zw * 0.5;
  float2 center_to_point = pos - (bounds.xy + half_size);
  const float antialias_threshold = 0.5;
  float2 corner_to_point = fabs(center_to_point) - half_size;
  float2 corner_center_to_point = corner_to_point + corner_radius;
  bool is_near_rounded_corner =
      corner_center_to_point.x >= 0.0 && corner_center_to_point.y >= 0.0;
  float2 straight_inner = corner_to_point + border_width;
  if (straight_inner.x < -antialias_threshold &&
      straight_inner.y < -antialias_threshold && !is_near_rounded_corner) {
    return background;
  }
  float outer_sdf = border_style == 2u
      ? continuous_corner_sdf(corner_center_to_point, corner_radius)
      : quad_sdf_impl(corner_center_to_point, corner_radius);
  float inner_sdf;
  if (corner_center_to_point.x <= 0.0 || corner_center_to_point.y <= 0.0) {
    inner_sdf = -max(straight_inner.x, straight_inner.y);
  } else if (straight_inner.x > 0.0 || straight_inner.y > 0.0) {
    inner_sdf = -1.0;
  } else {
    inner_sdf = -(outer_sdf + border_width);
  }
  float4 color = background;
  if (max(inner_sdf, outer_sdf) < antialias_threshold) {
    border_color.a *= saturate(antialias_threshold - inner_sdf);
    color = over(background, border_color);
  }
  return color * float4(1.0, 1.0, 1.0, saturate(antialias_threshold - outer_sdf));
}

float4 shade_rounded_border_quad(UberInput input, constant UberQuad &quad) {
  half2 rb = as_type<half2>(quad.aux0);
  half2 bc0 = as_type<half2>(quad.aux1);
  half2 bc1 = as_type<half2>(quad.aux2);
  float4 bounds = float4(quad.bounds.origin.x, quad.bounds.origin.y,
                         quad.bounds.size.width, quad.bounds.size.height);
  float4 border_color = float4(float(bc0.x), float(bc0.y), float(bc1.x), float(bc1.y));
  return shade_rounded_border(input.position.xy + input.pass_origin, bounds, input.color,
                              float(rb.x), float(rb.y), border_color,
                              (input.kind_flags >> 8) & 3u);
}

struct SolidPassUniforms {
  float2 inv_viewport;
  float2 pass_origin;
};

struct SolidUberInput {
  float4 position [[position]];
  float4 color [[flat]];
  float2 pass_origin [[flat]];
  float4 bounds [[flat]];
  float4 border_color [[flat]];
  float corner_radius [[flat]];
  float border_width [[flat]];
  uint kind_flags [[flat]];
};

vertex SolidUberInput solid_uber_vertex(
    uint vertex_id [[vertex_id]], uint instance [[instance_id]],
    constant UberSlot *slots [[buffer(2)]],
    constant SolidPassUniforms *pass [[buffer(GlobalInputIndex_ViewportSize)]]) {
  constant UberQuad &quad = slots[instance].quad;
  float2 unit = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  ClippedVertex clipped = clip_to_mask(unit, quad.bounds, quad.mask);
  float2 device_pos =
      (clipped.position - pass->pass_origin) * pass->inv_viewport + float2(-1., 1.);
  SolidUberInput output;
  output.position = float4(device_pos, 0., 1.);
  output.color = quad.color;
  output.pass_origin = pass->pass_origin;
  output.bounds = float4(quad.bounds.origin.x, quad.bounds.origin.y,
                         quad.bounds.size.width, quad.bounds.size.height);
  output.kind_flags = quad.kind_flags;
  if ((quad.kind_flags & 7u) == RoundedBorder) {
    half2 rb = as_type<half2>(quad.aux0);
    half2 bc0 = as_type<half2>(quad.aux1);
    half2 bc1 = as_type<half2>(quad.aux2);
    output.corner_radius = float(rb.x);
    output.border_width = float(rb.y);
    output.border_color = float4(float(bc0.x), float(bc0.y), float(bc1.x), float(bc1.y));
  } else {
    output.corner_radius = as_type<float>(quad.aux0);
    output.border_width = 0.0;
    output.border_color = float4(0.0);
  }
  return output;
}

fragment float4 solid_uber_fragment(
    SolidUberInput input [[stage_in]],
    constant FastRoundedClip *shapes [[buffer(28), function_constant(HAS_ROUNDED_CLIPS)]],
    constant uint &count [[buffer(29), function_constant(HAS_ROUNDED_CLIPS)]]) {
  float4 color = input.color;
  uint kind = input.kind_flags & 7u;
  if (kind == RoundedSolid) {
    float2 pos = input.position.xy + input.pass_origin;
    float2 half_size = input.bounds.zw * 0.5;
    float2 center_to_point = pos - (input.bounds.xy + half_size);
    float corner_radius = input.corner_radius;
    float2 ctp = fabs(center_to_point) - half_size + corner_radius;
    if (ctp.x > -0.5 || ctp.y > -0.5) {
      uint border_style = (input.kind_flags >> 8) & 3u;
      float outer_sdf = border_style == 2u
          ? continuous_corner_sdf(ctp, corner_radius)
          : quad_sdf_impl(ctp, corner_radius);
      color.a *= saturate(0.5 - outer_sdf);
    }
  } else if (kind == RoundedBorder) {
    color = shade_rounded_border(input.position.xy + input.pass_origin, input.bounds, color,
                                 input.corner_radius, input.border_width, input.border_color,
                                 (input.kind_flags >> 8) & 3u);
  }
  if (HAS_ROUNDED_CLIPS && (input.kind_flags & 2048u) != 0u) {
    color = fast_rounded_clip_color(color, input.position.xy, shapes, count, false);
  }
  return color;
}

fragment float4 shape_uber_fragment(
    UberInput input [[stage_in]],
    constant UberSlot *slots [[buffer(2)]],
    constant FastRoundedClip *shapes [[buffer(28), function_constant(HAS_ROUNDED_CLIPS)]],
    constant uint &count [[buffer(29), function_constant(HAS_ROUNDED_CLIPS)]]) {
  uint kind = input.kind_flags & 7u;
  float4 color = input.color;
  switch (kind) {
    case RoundedSolid:
      color = shade_rounded_solid(input, slots[input.instance].quad);
      break;
    case RoundedBorder:
      color = shade_rounded_border_quad(input, slots[input.instance].quad);
      break;
    case Shape:
      color = shade_shape(input, slots, slots[input.instance].quad);
      break;
    case ShadowKind:
      color = shade_shadow(input, slots, slots[input.instance].quad);
      break;
    case Wave:
      color = shade_wave(input, slots[input.instance].quad);
      break;
  }
  if (HAS_ROUNDED_CLIPS && (input.kind_flags & 2048u) != 0u) {
    color = fast_rounded_clip_color(color, input.position.xy, shapes, count, false);
  }
  return color;
}

fragment float4 uber_fragment(
    UberInput input [[stage_in]],
    constant UberSlot *slots [[buffer(2)]],
    array<texture2d<float>, 9> atlases [[texture(0)]],
    constant FastRoundedClip *shapes [[buffer(28), function_constant(HAS_ROUNDED_CLIPS)]],
    constant uint &count [[buffer(29), function_constant(HAS_ROUNDED_CLIPS)]]) {
  uint kind = input.kind_flags & 7u;
  float4 color = input.color;
  switch (kind) {
    case Mono:
    case Poly: {
      uint tex_index = (input.kind_flags >> 4) & 15u;
      color = shade_sprite(input, slots, atlases[tex_index]);
      break;
    }
    case RoundedSolid:
      color = shade_rounded_solid(input, slots[input.instance].quad);
      break;
    case RoundedBorder:
      color = shade_rounded_border_quad(input, slots[input.instance].quad);
      break;
    case Shape:
      color = shade_shape(input, slots, slots[input.instance].quad);
      break;
    case ShadowKind:
      color = shade_shadow(input, slots, slots[input.instance].quad);
      break;
    case Wave:
      color = shade_wave(input, slots[input.instance].quad);
      break;
  }
  if (HAS_ROUNDED_CLIPS && (input.kind_flags & 2048u) != 0u) {
    color = fast_rounded_clip_color(color, input.position.xy, shapes, count, false);
  }
  return color;
}

struct PathTileFragmentInput {
  float4 position [[position]];
  uint tile_id [[flat]];
  float2 pass_origin [[flat]];
  float4 curve_box [[flat]];
  PreparedBackground background;
};

vertex PathTileFragmentInput path_tile_vertex(
    uint vertex_id [[vertex_id]], uint tile_id [[instance_id]],
    constant PathTile *tiles [[buffer(PathTileInputIndex_Tiles)]],
    constant GpuPathPaint *paints [[buffer(PathTileInputIndex_Paints)]],
    constant PassUniforms *pass [[buffer(GlobalInputIndex_ViewportSize)]]) {
  PathTile tile = tiles[tile_id];
  GpuPathPaint paint = paints[tile.paint];

  float2 mask_top_left = float2(paint.content_mask.bounds.origin.x,
                                paint.content_mask.bounds.origin.y);
  float2 mask_bottom_right =
      mask_top_left + float2(paint.content_mask.bounds.size.width,
                             paint.content_mask.bounds.size.height);
  float2 top_left = clamp(float2(tile.top_left.x, tile.top_left.y),
                          mask_top_left, mask_bottom_right);
  float2 bottom_right = clamp(float2(tile.bottom_right.x, tile.bottom_right.y),
                              top_left, mask_bottom_right);
  float2 position =
      float2((vertex_id & 1u) != 0u ? bottom_right.x : top_left.x,
             (vertex_id & 2u) != 0u ? bottom_right.y : top_left.y);

  return PathTileFragmentInput{
      to_device_position_impl(position, pass),
      tile_id,
      pass->pass_origin,
      float4(tile.curves_top_left.x, tile.curves_top_left.y,
             tile.curves_bottom_right.x, tile.curves_bottom_right.y),
      prepare_background(paint.color)};
}

float monotone_quadratic_root(float a, float b, float c, float direction) {
  float discriminant = max(b * b - 4.0 * a * c, 0.0);
  float denominator = b + direction * sqrt(discriminant);
  if (denominator == 0.0) {
    return 0.0;
  }
  return saturate(-2.0 * c / denominator);
}

void add_curve_winding(PathCurve curve, float2 center, thread float2 &winding,
                       thread float2 &weight) {
  float2 p0 = float2(curve.p0.x, curve.p0.y);
  float2 p1 = float2(curve.p1.x, curve.p1.y);
  float2 a = float2(curve.a.x, curve.a.y);
  float2 b = float2(curve.b.x, curve.b.y);
  float min_x = min(p0.x, p1.x);
  float max_x = max(p0.x, p1.x);

  if (p0.y <= center.y && center.y < p1.y) {
    if (max_x <= center.x - 0.5) {
      winding.x += curve.sign;
    } else {
      float t = monotone_quadratic_root(a.y, b.y, p0.y - center.y, 1.0);
      float x = (a.x * t + b.x) * t + p0.x;
      float distance = center.x - x;
      winding.x += curve.sign * saturate(distance + 0.5);
      weight.x = max(weight.x, saturate(1.0 - 2.0 * abs(distance)));
    }
  }

  if (min_x <= center.x && center.x < max_x) {
    float direction = p1.x > p0.x ? 1.0 : -1.0;
    if (p1.y <= center.y - 0.5) {
      winding.y -= curve.sign * direction;
    } else if (p0.y < center.y + 0.5) {
      float t = monotone_quadratic_root(a.x, b.x, p0.x - center.x, direction);
      float y = (a.y * t + b.y) * t + p0.y;
      float distance = center.y - y;
      winding.y -= curve.sign * direction * saturate(distance + 0.5);
      weight.y = max(weight.y, saturate(1.0 - 2.0 * abs(distance)));
    }
  }
}

void correct_for_endpoint(float2 endpoint, float step, float2 reference,
                          float2 center, thread float2 &winding) {
  if (endpoint.x <= reference.x) {
    winding.x -= step * (float(endpoint.y <= center.y) -
                         float(endpoint.y <= reference.y));
  }
  if (endpoint.y <= reference.y && endpoint.x <= center.x) {
    winding.y += step;
  }
}

fragment float4 path_tile_fragment(
    PathTileFragmentInput input [[stage_in]],
    constant PathTile *tiles [[buffer(PathTileInputIndex_Tiles)]],
    constant PathCurve *curves [[buffer(PathTileInputIndex_Curves)]],
    constant GpuPathPaint *paints [[buffer(PathTileInputIndex_Paints)]]) {
  float2 pos = input.position.xy + input.pass_origin;
  float2 center = floor(pos) + 0.5;
  if (input.background.tag == 0u &&
      (any(center < input.curve_box.xy) || any(center > input.curve_box.zw))) {
    return input.background.color0;
  }
  PathTile tile = tiles[input.tile_id];
  GpuPathPaint paint = paints[tile.paint];
  float2 reference = float2(tile.reference.x, tile.reference.y);

  float2 winding = float2(float(tile.backdrop));
  float2 weight = float2(0.0);
  for (uint i = 0u; i < tile.curve_count; i++) {
    PathCurve curve = curves[tile.curve_start + i];
    float2 p0 = float2(curve.p0.x, curve.p0.y);
    float2 p1 = float2(curve.p1.x, curve.p1.y);
    if (min(p0.x, p1.x) >= center.x + 0.5) {
      break;
    }
    if (p0.y < center.y + 0.5) {
      add_curve_winding(curve, center, winding, weight);
      correct_for_endpoint(p0, curve.sign, reference, center, winding);
      correct_for_endpoint(p1, -curve.sign, reference, center, winding);
    }
  }

  float coverage =
      max(abs(dot(winding, weight)) / max(weight.x + weight.y, 1.0 / 65536.0),
          min(abs(winding.x), abs(winding.y)));
  coverage = paint.even_odd != 0u
                 ? 1.0 - abs(1.0 - fract(coverage * 0.5) * 2.0)
                 : saturate(coverage);

  if (coverage == 0.0) {
    return float4(0.0);
  }

  float4 color = background_color(input.background, paint.color, paint.bounds, pos);
  return float4(color.rgb, color.a * coverage);
}

struct SurfaceVertexOutput {
  float4 position [[position]];
  float2 texture_position;
};

struct SurfaceFragmentInput {
  float4 position [[position]];
  float2 texture_position;
};

vertex SurfaceVertexOutput surface_vertex(
    uint vertex_id [[vertex_id]], uint surface_id [[instance_id]],
    constant SurfaceBounds *surfaces [[buffer(SurfaceInputIndex_Surfaces)]],
    constant PassUniforms *pass [[buffer(GlobalInputIndex_ViewportSize)]]) {
  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  SurfaceBounds surface = surfaces[surface_id];
  ClippedVertex clipped =
      clip_to_mask(unit_vertex, surface.bounds, surface.content_mask.bounds);
  return SurfaceVertexOutput{
      to_device_position_impl(clipped.position, pass),
      clipped.unit_vertex};
}

fragment float4 surface_fragment(SurfaceFragmentInput input [[stage_in]],
                                 texture2d<float> y_texture
                                 [[texture(SurfaceInputIndex_YTexture)]],
                                 texture2d<float> cb_cr_texture
                                 [[texture(SurfaceInputIndex_CbCrTexture)]]) {
  constexpr sampler texture_sampler(mag_filter::linear, min_filter::linear);
  const float4x4 ycbcrToRGBTransform =
      float4x4(float4(+1.0000f, +1.0000f, +1.0000f, +0.0000f),
               float4(+0.0000f, -0.3441f, +1.7720f, +0.0000f),
               float4(+1.4020f, -0.7141f, +0.0000f, +0.0000f),
               float4(-0.7010f, +0.5291f, -0.8860f, +1.0000f));
  float4 ycbcr = float4(
      y_texture.sample(texture_sampler, input.texture_position).r,
      cb_cr_texture.sample(texture_sampler, input.texture_position).rg, 1.0);

  return saturate(ycbcrToRGBTransform * ycbcr);
}

struct NativeViewVertexOutput {
  float4 position [[position]];
  float opacity [[flat]];
  uint rounded [[flat]];
  float2 pass_origin [[flat]];
  float4 hole_bounds [[flat]];
  float4 hole_radii [[flat]];
};

vertex NativeViewVertexOutput native_view_vertex(
    uint vertex_id [[vertex_id]], uint native_view_id [[instance_id]],
    constant NativeViewBounds *native_views [[buffer(SurfaceInputIndex_Surfaces)]],
    constant PassUniforms *pass [[buffer(GlobalInputIndex_ViewportSize)]]) {
  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  NativeViewBounds native_view = native_views[native_view_id];
  ClippedVertex clipped = clip_to_mask(unit_vertex, native_view.bounds,
                                       native_view.content_mask.bounds);
  Corners_ScaledPixels radii = native_view.hole_corner_radii;
  uint rounded = (radii.top_left > 0. || radii.top_right > 0. ||
                  radii.bottom_right > 0. || radii.bottom_left > 0.)
                     ? 1u
                     : 0u;
  return NativeViewVertexOutput{
      to_device_position_impl(clipped.position, pass),
      native_view.opacity, rounded, pass->pass_origin,
      float4(native_view.bounds.origin.x, native_view.bounds.origin.y,
             native_view.bounds.size.width, native_view.bounds.size.height),
      float4(radii.top_left, radii.top_right, radii.bottom_right, radii.bottom_left)};
}

fragment float4 native_view_fragment(NativeViewVertexOutput input [[stage_in]]) {
  if (input.rounded == 0u) {
    return float4(1., 0., 0., input.opacity);
  }
  Bounds_ScaledPixels bounds;
  bounds.origin.x = input.hole_bounds.x;
  bounds.origin.y = input.hole_bounds.y;
  bounds.size.width = input.hole_bounds.z;
  bounds.size.height = input.hole_bounds.w;
  Corners_ScaledPixels radii;
  radii.top_left = input.hole_radii.x;
  radii.top_right = input.hole_radii.y;
  radii.bottom_right = input.hole_radii.z;
  radii.bottom_left = input.hole_radii.w;
  float distance = quad_sdf(input.position.xy + input.pass_origin, bounds, radii);
  return float4(1., 0., 0., input.opacity * saturate(0.5 - distance));
}

struct GroupVertexOutput {
  float4 position [[position]];
  float alpha [[flat]];
  uint has_mask [[flat]];
  float2 pass_origin [[flat]];
  float2 texture_origin [[flat]];
  float4 edges [[flat]];
  float blur_radius [[flat]];
};

vertex GroupVertexOutput group_vertex(
    uint vertex_id [[vertex_id]],
    constant GroupComposite *group [[buffer(GroupInputIndex_Group)]],
    constant PassUniforms *pass [[buffer(GlobalInputIndex_ViewportSize)]]) {
  float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  float2 origin = float2(group->bounds.origin.x, group->bounds.origin.y);
  float2 extent = float2(group->bounds.size.width, group->bounds.size.height);
  return GroupVertexOutput{
      to_device_position_impl(origin + unit_vertex * extent, pass),
      group->alpha, group->has_mask, pass->pass_origin, origin,
      float4(group->edges[0], group->edges[1], group->edges[2], group->edges[3]),
      group->blur_radius};
}

float4 group_texel(texture2d<float> source, float2 position) {
  uint2 texel = uint2(position);
  if (texel.x >= source.get_width() || texel.y >= source.get_height()) {
    return float4(0.);
  }
  return source.read(texel);
}

float4 group_color(texture2d<float> content, GroupVertexOutput input, float2 position) {
  float2 uv = position - input.texture_origin;
  float4 center = group_texel(content, uv);
  if (input.blur_radius <= 0.) return center;
  float4 edges = input.edges;
  float top = edges.z > 0. ? (edges.x + edges.z - position.y) / edges.z : 0.;
  float bottom = edges.w > 0. ? (position.y - edges.y + edges.w) / edges.w : 0.;
  float radius = input.blur_radius * smoothstep(0., 0.88, max(top, bottom));
  if (radius < 0.25) return center;
  constexpr sampler linear_sampler(coord::pixel, address::clamp_to_edge, filter::linear);
  float4 color = center * 0.12;
  float2 offset = float2(radius, 0.);
  for (int i = 0; i < 6; ++i) {
    color += content.sample(linear_sampler, uv + offset * 0.55) * 0.10;
    float2 outer = float2(0.8660254 * offset.x - 0.5 * offset.y, 0.5 * offset.x + 0.8660254 * offset.y);
    color += content.sample(linear_sampler, uv + outer * 1.2) * (0.28 / 6.);
    offset = float2(0.5 * offset.x - 0.8660254 * offset.y, 0.8660254 * offset.x + 0.5 * offset.y);
  }
  return color;
}

fragment float4 group_fragment(GroupVertexOutput input [[stage_in]],
                               texture2d<float> content
                               [[texture(GroupInputIndex_Texture)]]) {
  return group_color(content, input, input.position.xy + input.pass_origin) * input.alpha;
}

fragment float4 group_erase_fragment(GroupVertexOutput input [[stage_in]],
                                     texture2d<float> content
                                     [[texture(GroupInputIndex_Texture)]],
                                     texture2d<float> mask
                                     [[texture(GroupInputIndex_Mask)]]) {
  float2 texel = input.position.xy + input.pass_origin - input.texture_origin;
  float covered = group_color(content, input, input.position.xy + input.pass_origin).a;
  float shown = input.has_mask != 0u ? group_texel(mask, texel).r : 0.;
  return float4(0., 0., 0., input.alpha * saturate(covered + shown));
}

fragment float4 group_mask_add_fragment(GroupVertexOutput input [[stage_in]],
                                        texture2d<float> mask
                                        [[texture(GroupInputIndex_Mask)]]) {
  float2 texel = input.position.xy + input.pass_origin - input.texture_origin;
  float shown = input.has_mask != 0u ? group_texel(mask, texel).r : 0.;
  return float4(input.alpha * shown, 0., 0., input.alpha * shown);
}

float3 srgb_to_linear(float3 color) {
  return pow(color, float3(2.2));
}

float3 linear_to_srgb(float3 color) {
  return pow(color, float3(1.0 / 2.2));
}

float4 srgb_to_oklab(float4 color) {
  color = float4(srgb_to_linear(color.rgb), color.a);

  float l = 0.4122214708 * color.r + 0.5363325363 * color.g + 0.0514459929 * color.b;
  float m = 0.2119034982 * color.r + 0.6806995451 * color.g + 0.1073969566 * color.b;
  float s = 0.0883024619 * color.r + 0.2817188376 * color.g + 0.6299787005 * color.b;

  float l_ = pow(l, 1.0/3.0);
  float m_ = pow(m, 1.0/3.0);
  float s_ = pow(s, 1.0/3.0);

  return float4(
    0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
    1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
    0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
    color.a
  );
}

float4 oklab_to_srgb(float4 color) {
  float l_ = color.r + 0.3963377774 * color.g + 0.2158037573 * color.b;
  float m_ = color.r - 0.1055613458 * color.g - 0.0638541728 * color.b;
  float s_ = color.r - 0.0894841775 * color.g - 1.2914855480 * color.b;

  float l = l_ * l_ * l_;
  float m = m_ * m_ * m_;
  float s = s_ * s_ * s_;

  float3 linear_rgb = float3(
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s
  );

  return float4(linear_to_srgb(linear_rgb), color.a);
}

float4 to_device_position_impl(float2 position, constant PassUniforms *pass) {
  float2 device_position =
      (position - pass->pass_origin) * pass->inv_viewport + float2(-1., 1.);
  return float4(device_position, 0., 1.);
}

float4 to_device_position_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                                      TransformationMatrix transformation,
                                      constant PassUniforms *pass) {
  float2 position =
      unit_vertex * float2(bounds.size.width, bounds.size.height) +
      float2(bounds.origin.x, bounds.origin.y);

  float2 transformed_position = float2(
      position.x * transformation.rotation_scale[0][0] + position.y * transformation.rotation_scale[0][1] + transformation.translation[0],
      position.x * transformation.rotation_scale[1][0] + position.y * transformation.rotation_scale[1][1] + transformation.translation[1]);

  return to_device_position_impl(transformed_position, pass);
}

float pick_corner_radius(float2 center_to_point, Corners_ScaledPixels corner_radii) {
  if (center_to_point.x < 0.) {
    if (center_to_point.y < 0.) {
      return corner_radii.top_left;
    } else {
      return corner_radii.bottom_left;
    }
  } else {
    if (center_to_point.y < 0.) {
      return corner_radii.top_right;
    } else {
      return corner_radii.bottom_right;
    }
  }
}

float quad_sdf(float2 point, Bounds_ScaledPixels bounds,
               Corners_ScaledPixels corner_radii) {
  float2 half_size = float2(bounds.size.width, bounds.size.height) * 0.5;
  float2 center = float2(bounds.origin.x, bounds.origin.y) + half_size;
  float2 center_to_point = point - center;
  float corner_radius = pick_corner_radius(center_to_point, corner_radii);
  float2 corner_to_point = fabs(center_to_point) - half_size;
  float2 corner_center_to_point = corner_to_point + corner_radius;
  return quad_sdf_impl(corner_center_to_point, corner_radius);
}

float continuous_corner_sdf(float2 corner_center_to_point, float corner_radius) {
  const float exponent = 3.25;
  if (corner_radius == 0.0 || any(corner_center_to_point <= 0.0)) {
    return quad_sdf_impl(corner_center_to_point, corner_radius);
  }
  float2 scaled = corner_center_to_point / corner_radius;
  float norm = pow(pow(scaled.x, exponent) + pow(scaled.y, exponent), 1.0 / exponent);
  float slope = length(pow(scaled / norm, float2(exponent - 1.0)));
  return (norm - 1.0) * corner_radius / slope;
}

float quad_sdf_impl(float2 corner_center_to_point, float corner_radius) {
  if (corner_radius == 0.0) {
    return max(corner_center_to_point.x, corner_center_to_point.y);
  } else {
    float signed_distance_to_inset_quad =
        length(max(float2(0.0), corner_center_to_point)) +
        min(0.0, max(corner_center_to_point.x, corner_center_to_point.y));
    return signed_distance_to_inset_quad - corner_radius;
  }
}

ClippedVertex clip_to_mask(float2 unit_vertex, Bounds_ScaledPixels bounds,
                           Bounds_ScaledPixels mask) {
  float2 bounds_origin = float2(bounds.origin.x, bounds.origin.y);
  float2 bounds_size = float2(bounds.size.width, bounds.size.height);
  float2 mask_origin = float2(mask.origin.x, mask.origin.y);
  float2 mask_size = float2(mask.size.width, mask.size.height);
  float2 origin = max(bounds_origin, mask_origin);
  float2 corner = min(bounds_origin + bounds_size, mask_origin + mask_size);
  float2 size = max(corner - origin, float2(0.));

  ClippedVertex result;
  result.position = origin + unit_vertex * size;
  result.unit_vertex = select(float2(0.), (result.position - bounds_origin) / bounds_size, bounds_size > float2(0.));
  return result;
}

float4 distance_from_clip_rect_transformed(float2 unit_vertex, Bounds_ScaledPixels bounds,
                                           Bounds_ScaledPixels clip_bounds,
                                           TransformationMatrix transformation) {
  float2 position =
      unit_vertex * float2(bounds.size.width, bounds.size.height) +
      float2(bounds.origin.x, bounds.origin.y);
  float2 transformed_position = float2(
      position.x * transformation.rotation_scale[0][0] + position.y * transformation.rotation_scale[0][1] + transformation.translation[0],
      position.x * transformation.rotation_scale[1][0] + position.y * transformation.rotation_scale[1][1] + transformation.translation[1]);

  return float4(transformed_position.x - clip_bounds.origin.x,
                clip_bounds.origin.x + clip_bounds.size.width - transformed_position.x,
                transformed_position.y - clip_bounds.origin.y,
                clip_bounds.origin.y + clip_bounds.size.height - transformed_position.y);
}

float4 over(float4 below, float4 above) {
  float alpha = above.a + below.a * (1.0 - above.a);
  float3 premultiplied =
      above.rgb * above.a + below.rgb * below.a * (1.0 - above.a);
  return float4(premultiplied / (alpha == 0.0 ? 1.0 : alpha), alpha);
}

PreparedBackground prepare_background(Fill background) {
  PreparedBackground prepared;
  prepared.tag = background.flags & 255u;
  prepared.color0 = background.first;
  prepared.color1 = background.second;
  if (prepared.tag == 1u && (background.flags >> 8) == 1u) {
    prepared.color0 = srgb_to_oklab(prepared.color0);
    prepared.color1 = srgb_to_oklab(prepared.color1);
  }
  return prepared;
}

float dither_offset(float2 position) {
  uint2 cell = uint2(position) & uint2(3u);
  uint z = cell.x ^ cell.y;
  uint threshold = ((z & 1u) << 3) | ((cell.y & 1u) << 2) | (z & 2u) |
                   ((cell.y & 2u) >> 1);
  return (float(threshold) + 0.5) * (1.0 / 8.0) - 1.0;
}

float4 background_color(PreparedBackground prepared, Fill background,
                        Bounds_ScaledPixels bounds, float2 position) {
  float4 color = prepared.color0;
  if (prepared.tag == 0u) {
    return color;
  }

  float2 origin = float2(bounds.origin.x, bounds.origin.y);
  float2 size = float2(bounds.size.width, bounds.size.height);

  switch (prepared.tag) {
    case 1: {
      float radians = (fmod(background.angle, 360.0) - 90.0) * (M_PI_F / 180.0);
      float2 direction = float2(cos(radians), sin(radians));

      if (size.x > size.y) {
        direction.y *= size.y / size.x;
      } else {
        direction.x *= size.x / size.y;
      }

      float extent = abs(direction.x) > abs(direction.y) ? size.x : size.y;
      float direction_length = length(direction);
      float span = background.end - background.start;
      float offset = 0.5 - background.start;

      float3 gradient = float3(0.0);
      if (direction_length != 0.0 && extent != 0.0) {
        if (span == 0.0) {
          const float STEP = 1e30;
          gradient = float3(direction / (direction_length * extent) * STEP, offset * STEP);
        } else {
          gradient = float3(direction / (direction_length * extent * span), offset / span);
        }
      }
      float2 center = origin + size * 0.5;
      float t = saturate(dot(position - center, gradient.xy) + gradient.z);
      color = mix(prepared.color0, prepared.color1, t);
      if ((background.flags >> 8) == 1u) {
        color = oklab_to_srgb(color);
      }

      float dither = dither_offset(position);
      color.rgb = saturate(color.rgb + dither * (1.0 / 255.0));
      color.a = saturate(color.a + dither * min(1.5 / 255.0, color.a));
      break;
    }
    case 2: {
      float pattern_height_encoded = abs(background.angle);
      float pattern_width = (pattern_height_encoded / 65535.0) / 255.0;
      float pattern_interval = fmod(pattern_height_encoded, 65535.0) / 255.0;
      float pattern_height = pattern_width + pattern_interval;
      float stripe_angle = M_PI_F / 4.0;
      float2 stripe_direction = float2(cos(stripe_angle), sin(stripe_angle));
      float pattern_period = pattern_height * sin(stripe_angle);
      float threshold = pattern_period * (pattern_width / pattern_height) * 0.5;
      float2 relative = position - origin;
      if (background.angle < 0.0) {
        relative.y = size.y - relative.y;
      }
      float pattern = fmod(dot(relative, stripe_direction), pattern_period);
      float distance = min(pattern, pattern_period - pattern) - threshold;
      color.a *= saturate(0.5 - distance);
      break;
    }
    case 3: {
      float cell_size = background.angle;
      float2 relative_position = position - origin;
      float x_index = floor(relative_position.x / cell_size);
      float y_index = floor(relative_position.y / cell_size);
      color.a *= saturate(fmod(x_index + y_index, 2.0));
      break;
    }
  }

  return color;
}

bool has_rounded_corners(Corners_ScaledPixels corner_radii) {
  return corner_radii.top_left != 0.0 || corner_radii.top_right != 0.0 ||
         corner_radii.bottom_right != 0.0 || corner_radii.bottom_left != 0.0;
}
