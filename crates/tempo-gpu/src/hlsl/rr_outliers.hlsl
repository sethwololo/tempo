// The reflections' lone bright points held to their neighbours' brightness, for DLSS Ray
// Reconstruction (`crate::rroutliers`). The title's temporal resolve of its opaque reflections
// has just written them, RGB9E5 in a 32-bit word per pixel; a copy of what it wrote is read here
// and the resolve's texture written where a pixel is brighter than its neighbours allow.
//
// A pixel's brightness is its luminance L, compressed as L / (1 + L) so that one point a
// thousand times its neighbours does not make the neighbourhood's spread a thousand times wider.
// Over the 5x5 pixels around it, the pixel left out, the mean m and the deviation s of that
// value give the most the pixel may hold, m + k s; above it, the pixel's colour is scaled down
// to it. A bright patch of a few pixels is its own neighbourhood and is left as it is; a point
// alone among darker pixels is brought to them.
//
// RGB9E5 is DXGI_FORMAT_R9G9B9E5_SHAREDEXP's layout: three 9-bit mantissas (red in the low bits)
// under a 5-bit exponent with a bias of 15 and no implied leading one.
#define RS "RootConstants(num32BitConstants=4, b0), DescriptorTable(UAV(u0), SRV(t0))"

cbuffer Params : register(b0) {
    uint width;
    uint height;
    // k: how many deviations above the neighbours' mean a pixel may be.
    float spread;
    // 1: a pixel brought down is painted magenta (to see where the pass acts).
    uint tint;
};

RWTexture2D<uint> lit : register(u0);
Texture2D<uint> written : register(t0);

float3 rgb9e5(uint word) {
    float scale = exp2(float(int(word >> 27) - 15 - 9));
    return float3(word & 0x1ff, (word >> 9) & 0x1ff, (word >> 18) & 0x1ff) * scale;
}

uint to_rgb9e5(float3 c) {
    // The largest the format holds: 511/512 of 2^16.
    c = clamp(c, 0.0, 65408.0);
    float most = max(c.r, max(c.g, c.b));
    // The shared exponent: the smallest that holds the largest channel in 9 bits.
    int e = max(-16, int(floor(log2(max(most, 1e-30))))) + 1 + 15;
    float step = exp2(float(e - 15 - 9));
    if (uint(floor(most / step + 0.5)) == 512) {
        e += 1;
        step *= 2.0;
    }
    uint3 q = min(uint3(floor(c / step + 0.5)), 511u);
    return (uint(e) << 27) | (q.b << 18) | (q.g << 9) | q.r;
}

float luminance(float3 c) {
    return dot(c, float3(0.2126, 0.7152, 0.0722));
}

float squeezed(float l) {
    return l / (1.0 + l);
}

[RootSignature(RS)]
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= width || id.y >= height) {
        return;
    }
    int2 at = int2(id.xy);
    uint own = written[at];
    float3 colour = rgb9e5(own);
    float l = luminance(colour);
    if (l <= 0.0) {
        return;
    }
    float m1 = 0.0;
    float m2 = 0.0;
    float n = 0.0;
    int2 last = int2(width, height) - 1;
    [unroll]
    for (int dy = -2; dy <= 2; dy++) {
        [unroll]
        for (int dx = -2; dx <= 2; dx++) {
            if (dx == 0 && dy == 0) {
                continue;
            }
            int2 q = clamp(at + int2(dx, dy), int2(0, 0), last);
            float y = squeezed(luminance(rgb9e5(written[q])));
            m1 += y;
            m2 += y * y;
            n += 1.0;
        }
    }
    m1 /= n;
    m2 /= n;
    float most = m1 + spread * sqrt(max(m2 - m1 * m1, 0.0));
    float y = squeezed(l);
    if (y <= most) {
        return;
    }
    // Back from the squeezed value; `most` < 1 always, as every y is.
    float held = most / max(1.0 - most, 1e-6);
    float3 brought = tint != 0 ? float3(held, 0.0, held) : colour * (held / l);
    lit[at] = to_rgb9e5(brought);
}
