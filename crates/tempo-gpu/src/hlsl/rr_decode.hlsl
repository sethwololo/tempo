cbuffer Constants : register(b0)
{
    uint width;
    uint height;
    // bit 0: a hit distance snapshot is bound; bit 1: depth is inverted (1
    // near); bit 2: depth is bound
    uint flags;
    float near_plane;
    float far_plane;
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

float linear_depth(float d)
{
    float rz = (flags & 2u) != 0u ? d : 1.0 - d;
    if (!(rz > 1e-6) || !isfinite(rz))
        return 0.0;
    return (near_plane * far_plane) / (near_plane + rz * (far_plane - near_plane));
}

// The title's 24-bit octahedral normal: green, blue, alpha bytes; 12 bits
// of u, then 12 of v, low byte first.
float3 oct24(float4 t)
{
    uint3 b = (uint3)round(saturate(t.yzw) * 255.0);
    uint u = b.x | ((b.y & 15u) << 8);
    uint v = (b.y >> 4) | (b.z << 4);
    float2 e = float2(u, v) * (2.0 / 4095.0) - 1.0;
    float3 n = float3(e, 1.0 - abs(e.x) - abs(e.y));
    float f = saturate(-n.z);
    n.x += n.x >= 0.0 ? -f : f;
    n.y += n.y >= 0.0 ? -f : f;
    return normalize(n);
}

[RootSignature(RR_ROOT)]
[numthreads(8, 8, 1)]
void tempo_rr_decode(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= width || id.y >= height)
        return;
    albedo_out[id.xy] = float4(albedo_in[id.xy].rgb, 1.0);
    float4 t = normals_in[id.xy];
    // Red holds smoothness.
    normal_roughness_out[id.xy] = float4(oct24(t), saturate(1.0 - t.x));
    float3 s = saturate(specular_in[id.xy].rgb);
    float3 a = 1.0 - s * s;
    specular_out[id.xy] = float4(1.0 - a * a, 1.0);

    // The hit distance: rough surfaces (roughness 0.48 and up) hold a steady
    // 64 m, so wide stochastic rays shimmer no history away; glossy ones take
    // a 5x5 harmonic mean of the half-size snapshot around them, neighbours
    // on another depth left out (a linear-depth step over 4 %), faded in
    // from 0.48 to 0.36.
    float rough = saturate(1.0 - t.x);
    float hit = 64.0;
    if ((flags & 1u) != 0u && rough < 0.48)
    {
        int2 half_max = int2(max(int(width >> 1) - 1, 0), max(int(height >> 1) - 1, 0));
        int2 full_max = int2(int(width) - 1, int(height) - 1);
        int2 hc = clamp(int2(id.xy >> 1), int2(0, 0), half_max);
        bool has_depth = (flags & 4u) != 0u;
        float zc = has_depth ? linear_depth(depth_in[id.xy]) : 0.0;
        float eps = zc > 0.0 ? max(zc * 0.04, 0.08) : 1e9;
        float inv_sum = 0.0;
        float w_sum = 0.0;
        [unroll] for (int dy = -2; dy <= 2; ++dy)
        {
            [unroll] for (int dx = -2; dx <= 2; ++dx)
            {
                int2 q = clamp(hc + int2(dx, dy), int2(0, 0), half_max);
                float raw = hit_in.Load(int3(q, 0)).x;
                float d = abs(raw);
                if (!isfinite(raw) || d <= 0.001)
                    continue;
                float w = (dx == 0 && dy == 0) ? 3.0 : 1.0 / (1.0 + 0.5 * float(dx * dx + dy * dy));
                if (has_depth && zc > 0.0 && (dx != 0 || dy != 0))
                {
                    float zq = linear_depth(depth_in.Load(int3(clamp(q * 2, int2(0, 0), full_max), 0)));
                    if (zq <= 0.0 || abs(zq - zc) > eps)
                        continue;
                }
                inv_sum += w / clamp(d, 0.12, 64.0);
                w_sum += w;
            }
        }
        if (inv_sum > 0.0)
            hit = lerp(64.0, clamp(w_sum / inv_sum, 0.12, 64.0), saturate((0.48 - rough) / 0.12));
    }
    hit_distance_out[id.xy] = hit;
}
