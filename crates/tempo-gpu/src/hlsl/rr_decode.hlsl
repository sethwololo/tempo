cbuffer Constants : register(b0)
{
    uint width;
    uint height;
    // bit 0: a hit distance snapshot is bound; bit 1: depth is inverted (1
    // near); bit 2: depth is bound
    uint flags;
    // bit 3: the panes' layer and distance are bound; bit 4: the albedo
    // under a pane is darkened
    float near_plane;
    float far_plane;
    // The projection's scale across and up (`ViewToClip` [0][0], [1][1]).
    float projection_x;
    float projection_y;
    uint padding;
    // The camera's axes in the world: right, up, and the way it looks.
    float4 camera_right;
    float4 camera_up;
    float4 camera_forward;
};
Texture2D<float4> albedo_in : register(t0);
Texture2D<float4> normals_in : register(t1);
Texture2D<float4> specular_in : register(t2);
RWTexture2D<float4> albedo_out : register(u0);
RWTexture2D<float4> normal_roughness_out : register(u1);
RWTexture2D<float4> specular_out : register(u2);
// The reflections' hit distance (`crate::rrhit`): half size, signed metres
// in red.
Texture2D<float4> hit_in : register(t3);
Texture2D<float> depth_in : register(t4);
RWTexture2D<float> hit_distance_out : register(u3);
// The panes' layer (`crate::rrglass`), the scene's size: the 24-bit
// octahedral normal (12 bits of u, then 12 of v) with a 5-bit roughness
// above it, then the pane's depth as a float (inverted, as the scene's);
// nothing where there is no pane.
Texture2D<uint2> glass_layer : register(t5);
// The hit distance of the rays the panes reflect, at the reflections' size:
// metres in red; 0 nothing, -1 a texel not traced, 10000 a ray that met
// nothing.
Texture2D<float2> glass_distance : register(t6);

// A reflected ray that met nothing holds 10000 (signed), this much or more
// (docs/notes/rt-reflection-denoiser.md).
#define MISS 9999.0

float linear_depth(float d)
{
    float rz = (flags & 2u) != 0u ? d : 1.0 - d;
    if (!(rz > 1e-6) || !isfinite(rz))
        return 0.0;
    return (near_plane * far_plane) / (near_plane + rz * (far_plane - near_plane));
}

// An octahedral normal of 12 bits an axis.
float3 octahedral(uint u, uint v)
{
    float2 e = float2(u, v) * (2.0 / 4095.0) - 1.0;
    float3 n = float3(e, 1.0 - abs(e.x) - abs(e.y));
    float f = saturate(-n.z);
    n.x += n.x >= 0.0 ? -f : f;
    n.y += n.y >= 0.0 ? -f : f;
    return normalize(n);
}

// The title's 24-bit octahedral normal: green, blue, alpha bytes; 12 bits
// of u, then 12 of v, low byte first.
float3 oct24(float4 t)
{
    uint3 b = (uint3)round(saturate(t.yzw) * 255.0);
    return octahedral(b.x | ((b.y & 15u) << 8), (b.y >> 4) | (b.z << 4));
}

// A pane's word in the layer: a normal there (bits 0 to 23) and a depth.
bool pane_at(uint2 word)
{
    return (word.x & 0xffffffu) != 0u && asfloat(word.y) > 0.0;
}

float3 pane_normal(uint word)
{
    return octahedral(word & 0xfffu, (word >> 12) & 0xfffu);
}

// The offsets the panes' distance is looked for at, nearest first: the 24
// around the texel, by their distance from it.
static const int2 AROUND[24] = {
    int2(0, -1), int2(-1, 0), int2(1, 0), int2(0, 1),
    int2(-1, -1), int2(1, -1), int2(-1, 1), int2(1, 1),
    int2(0, -2), int2(-2, 0), int2(2, 0), int2(0, 2),
    int2(-1, -2), int2(1, -2), int2(-2, -1), int2(2, -1), int2(-2, 1), int2(2, 1), int2(-1, 2), int2(1, 2),
    int2(-2, -2), int2(2, -2), int2(-2, 2), int2(2, 2),
};

float3 finite_or_zero(float3 v)
{
    return float3(isfinite(v.x) ? v.x : 0.0, isfinite(v.y) ? v.y : 0.0, isfinite(v.z) ? v.z : 0.0);
}

// The specular albedo ray reconstruction takes is the material's F0
// integrated with the environment BRDF, which depends on the view: NVIDIA's
// fit, `EnvBRDFApprox2` of its public guide (Streamline
// `docs/ProgrammingGuideDLSS_RR.md`, 4.2.1; after Ray Tracing Gems, chapter
// 32), `alpha` the roughness squared.
float3 environment_brdf(float3 f0, float alpha, float n_dot_v)
{
    float nov = abs(n_dot_v);
    float4 x = float4(1.0, nov, nov * nov, nov * nov * nov);
    float4 y = float4(1.0, alpha, alpha * alpha, alpha * alpha * alpha);
    float2x2 m1 = float2x2(0.99044, -1.28514, 1.29678, -0.755907);
    float3x3 m2 = float3x3(1.0, 2.92338, 59.4188, 20.3225, -27.0302, 222.592, 121.563, 626.13, 316.627);
    float2x2 m3 = float2x2(0.0365463, 3.32707, 9.0632, -9.04756);
    float3x3 m4 = float3x3(1.0, 3.59685, -1.36772, 9.04401, -16.3174, 9.22949, 5.56589, 19.7886, -20.2123);
    float bias = dot(mul(m1, x.xy), y.xy) / dot(mul(m2, x.xyw), y.xyw);
    float scale = dot(mul(m3, x.xy), y.xy) / dot(mul(m4, x.xzw), y.xyw);
    // (The guide's: no bias where there is no specular reflectance.)
    bias *= saturate(f0.g * 50.0);
    return f0 * max(0.0, scale) + max(0.0, bias);
}

[RootSignature(RR_ROOT)]
[numthreads(8, 8, 1)]
void tempo_rr_decode(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= width || id.y >= height)
        return;
    float3 alb = albedo_in[id.xy].rgb;
    float4 t = normals_in[id.xy];
    float3 s = specular_in[id.xy].rgb;
    bool has_depth = (flags & 4u) != 0u;
    // The far plane, or no guide at all: no surface (the sky). Its targets
    // hold whatever was drawn there before, so it gets neutral guides: grey
    // albedo, no normal, no specular, a reflection that goes far.
    float far_rz = has_depth ? ((flags & 2u) != 0u ? depth_in[id.xy] : 1.0 - depth_in[id.xy]) : 1.0;
    // A pane in front of the scene (bound only beside an inverted depth: a
    // nearer one's is larger), whose guides replace the scene's behind it.
    uint2 pane = uint2(0u, 0u);
    bool glass = false;
    if ((flags & 8u) != 0u)
    {
        pane = glass_layer[id.xy];
        glass = pane_at(pane) && asfloat(pane.y) >= depth_in[id.xy] * 0.999;
    }
    bool sky = (has_depth ? far_rz <= 0.0 : (!any(alb) && !any(t) && !any(s))) && !glass;
    // How far a reflected ray that met nothing went: the far plane, at most
    // a kilometre.
    float max_hit = (isfinite(far_plane) && far_plane > 1.0) ? min(far_plane, 1000.0) : 1000.0;
    if (sky)
    {
        albedo_out[id.xy] = float4(0.5, 0.5, 0.5, 1.0);
        normal_roughness_out[id.xy] = 0.0;
        specular_out[id.xy] = float4(0.0, 0.0, 0.0, 1.0);
        hit_distance_out[id.xy] = max_hit;
        return;
    }
    // (Under a pane with the sky behind it the targets hold whatever was
    // drawn there before: grey.)
    alb = glass && far_rz <= 0.0 ? float3(0.5, 0.5, 0.5) : max(finite_or_zero(alb), 0.0);
    // A normal that is not one (no such bytes from an 8-bit target, but a
    // float one could hold them) reads as rough and facing up.
    if (!all(isfinite(t)) || any(t < 0.0))
        t = float4(0.0, 0.0, 8.0 / 255.0, 128.0 / 255.0);
    float3 normal = oct24(t);
    // Red holds smoothness.
    float rough = saturate(1.0 - t.x);
    s = saturate(finite_or_zero(s));
    float3 a = 1.0 - s * s;
    float3 f0 = 1.0 - a * a;
    if (glass)
    {
        // The pane's own: its normal, its roughness, the F0 of glass.
        normal = pane_normal(pane.x);
        rough = float((pane.x >> 24) & 31u) / 31.0;
        f0 = 0.04;
    }
    normal_roughness_out[id.xy] = float4(normal, rough);
    // The view ray through this pixel, in the world.
    float2 ndc = ((float2(id.xy) + 0.5) / float2(width, height) * 2.0 - 1.0) * float2(1.0, -1.0);
    float3 ray = normalize(ndc.x / projection_x * camera_right.xyz + ndc.y / projection_y * camera_up.xyz + camera_forward.xyz);
    float3 spec = environment_brdf(f0, rough * rough, dot(normal, -ray));
    specular_out[id.xy] = float4(spec, 1.0);
    if (glass && (flags & 16u) != 0u)
    {
        // What the pane reflects is not lit through it: the albedo behind
        // it darkened by the pane's reflectance, more on a smooth one.
        float fresnel = saturate(max(spec.r, max(spec.g, spec.b)));
        alb *= saturate(1.0 - saturate(fresnel * 2.5 + 0.35 * (1.0 - rough)));
    }
    albedo_out[id.xy] = float4(alb, 1.0);
    // How far a pane's reflected ray went: the distance at its texel, or
    // the nearest of the 24 around it that lies on the same pane (normals
    // within about 18 degrees); a ray that met nothing went far; none at
    // all, a steady 64 m.
    if (glass)
    {
        uint gw, gh;
        glass_distance.GetDimensions(gw, gh);
        int2 grid_max = int2(int(gw) - 1, int(gh) - 1);
        int2 full_max = int2(int(width) - 1, int(height) - 1);
        int2 c = min(int2(id.xy * uint2(gw, gh) / uint2(width, height)), grid_max);
        float d = glass_distance.Load(int3(c, 0)).x;
        bool found = isfinite(d) && d > 0.0;
        [loop] for (uint i = 0u; i < 24u && !found; ++i)
        {
            int2 q = c + AROUND[i];
            int2 at = int2(id.xy) + AROUND[i];
            if (any(q < 0) || any(q > grid_max) || any(at < 0) || any(at > full_max))
                continue;
            float dq = glass_distance.Load(int3(q, 0)).x;
            if (!isfinite(dq) || dq <= 0.0)
                continue;
            uint2 other = glass_layer.Load(int3(at, 0));
            if (!pane_at(other) || dot(normal, pane_normal(other.x)) <= 0.95)
                continue;
            d = dq;
            found = true;
        }
        hit_distance_out[id.xy] = !found ? 64.0 : (d >= MISS ? max_hit : clamp(d, 0.05, max_hit));
        return;
    }

    // The hit distance. Rough surfaces (roughness 0.48 and up) hold a steady
    // 64 m, so their wide stochastic rays do not move the reflection about
    // from frame to frame (taken further, to 0.85, an edge beside a bright
    // light flickers: docs/notes/rt-reflection-denoiser.md). Glossy ones
    // take a 3x3 mean of the half-size snapshot around the pixel, weighted
    // to its centre, the neighbours on another surface left out (a
    // linear-depth step over 4 %, or normals more than about 25 degrees
    // apart). A ray that met nothing went far (`max_hit`), when the centre's
    // did or every one kept did; it stays out of the mean, so a reflection
    // beside the sky is not pulled away.
    float hit = 64.0;
    if ((flags & 1u) != 0u && rough < 0.48)
    {
        int2 half_max = int2(max(int(width >> 1) - 1, 0), max(int(height >> 1) - 1, 0));
        int2 full_max = int2(int(width) - 1, int(height) - 1);
        int2 hc = clamp(int2(id.xy >> 1), int2(0, 0), half_max);
        float zc = has_depth ? linear_depth(depth_in[id.xy]) : 0.0;
        float eps = zc > 0.0 ? max(zc * 0.04, 0.08) : 1e9;
        float d_sum = 0.0;
        float w_sum = 0.0;
        bool centre_missed = false;
        uint missed = 0u;
        [unroll] for (int dy = -1; dy <= 1; ++dy)
        {
            [unroll] for (int dx = -1; dx <= 1; ++dx)
            {
                int2 q = hc + int2(dx, dy);
                if (any(q < 0) || any(q > half_max))
                    continue;
                float raw = hit_in.Load(int3(q, 0)).x;
                float d = abs(raw);
                if (!isfinite(raw) || d <= 0.001)
                    continue;
                bool centre = dx == 0 && dy == 0;
                if (!centre)
                {
                    int2 dq = clamp(q * 2, int2(0, 0), full_max);
                    if (has_depth && zc > 0.0)
                    {
                        float zq = linear_depth(depth_in.Load(int3(dq, 0)));
                        if (zq <= 0.0 || abs(zq - zc) > eps)
                            continue;
                    }
                    float4 tq = normals_in.Load(int3(dq, 0));
                    if (!all(isfinite(tq)) || any(tq < 0.0) || !any(tq))
                        continue;
                    if (dot(normal, oct24(tq)) < 0.90)
                        continue;
                }
                if (d >= MISS)
                {
                    centre_missed = centre_missed || centre;
                    missed += 1u;
                    continue;
                }
                float w = centre ? 4.0 : ((dx == 0 || dy == 0) ? 2.0 : 1.0);
                d_sum += w * clamp(d, 0.05, max_hit);
                w_sum += w;
            }
        }
        if (centre_missed)
            hit = max_hit;
        else if (w_sum > 0.0)
            hit = clamp(d_sum / w_sum, 0.05, max_hit);
        else if (missed > 0u)
            hit = max_hit;
    }
    hit_distance_out[id.xy] = hit;
}
