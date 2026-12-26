cbuffer Constants : register(b0) {
    // What sharpens here: 0 nothing, 1 CAS, 2 RCAS, 3 LumaSharpen; and its weight.
    uint sharpener;
    float weight;
    float vibrance;
    // Nits of the paper white where the target holds nits (HDR), else 0.
    float white;
    float3 balance;
    // The brightest the target holds, coded: 1, or in nits the peak's.
    float top;
    int2 last;
    // CAS: the part its result has in the picture. RCAS: the part noise takes from it.
    // LumaSharpen: the most it moves the luma, and its radius in pixels.
    float detail;
    float radius;
};
Texture2D<float4> picture : register(t0);
SamplerState smooth : register(s0);

static const float3 LUMA_709 = float3(0.2126, 0.7152, 0.0722);
static const float3 LUMA_AP1 = float3(0.2722287, 0.6740818, 0.0536895);

// The colour as the maths takes it, and back (module comment).
float3 coded(float3 c) {
    return white > 0.0 ? pow(max(c, 0.0) / white, 1.0 / 2.2) : c;
}
float3 stored(float3 v) {
    return white > 0.0 ? pow(max(v, 0.0), 2.2) * white : max(v, 0.0);
}
float luma_of(float3 v) {
    return dot(v, white > 0.0 ? LUMA_AP1 : LUMA_709);
}

void vs(uint id : SV_VertexID, out float4 position : SV_Position) {
    // One triangle over the whole target.
    float2 at = float2((id << 1) & 2, id & 2);
    position = float4(at * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

// `cas` and `rcas` are adapted from AMD's FidelityFX SDK 1.1.4 (`casFilterNoScaling` of
// `sdk/include/FidelityFX/gpu/cas/ffx_cas.h`, `FsrRcasF` of `gpu/fsr1/ffx_fsr1.h`):
//
// Copyright (C) 2024 Advanced Micro Devices, Inc.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files(the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and /or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions :
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

// A pixel of the picture from 0 to 1, as both filters take it.
float3 texel(int2 p) {
    return coded(picture.Load(int3(clamp(p, int2(0, 0), last), 0)).rgb) / top;
}

// Contrast Adaptive Sharpening of the pixel `e` at `p`: the four beside it taken from it, by
// more where all nine lie far from black and white. The green's weight serves the three.
float3 cas(int2 p, float3 e) {
    float3 a = texel(p + int2(-1, -1));
    float3 b = texel(p + int2(0, -1));
    float3 c = texel(p + int2(1, -1));
    float3 d = texel(p + int2(-1, 0));
    float3 f = texel(p + int2(1, 0));
    float3 g = texel(p + int2(-1, 1));
    float3 h = texel(p + int2(0, 1));
    float3 i = texel(p + int2(1, 1));
    // The cross's and the nine's, summed: twice as large.
    float3 low = min(min(min(d, e), min(f, b)), h);
    low += min(low, min(min(a, c), min(g, i)));
    float3 high = max(max(max(d, e), max(f, b)), h);
    high += max(high, max(max(a, c), max(g, i)));
    float3 room = sqrt(saturate(min(low, 2.0 - high) / max(high, 1e-5)));
    float w = room.g * weight;
    return ((b + d + f + h) * w + e) / (1.0 + 4.0 * w);
}

// Robust Contrast Adaptive Sharpening of the pixel `e` at `p`: as much as the five allow before
// one clips, up to the limit past which it looks wrong, and half of it where the pixel looks
// like noise (the title's grain is in the picture already).
float3 rcas(int2 p, float3 e) {
    float3 b = texel(p + int2(0, -1));
    float3 d = texel(p + int2(-1, 0));
    float3 f = texel(p + int2(1, 0));
    float3 h = texel(p + int2(0, 1));
    float3 low = min(min(b, d), min(f, h));
    float3 high = max(max(b, d), max(f, h));
    float3 to_black = low / max(4.0 * high, 1e-5);
    float3 to_white = (1.0 - high) / min(4.0 * low - 4.0, -1e-5);
    float3 lobes = max(-to_black, to_white);
    float lobe = max(-(0.25 - 1.0 / 16.0), min(max(lobes.r, max(lobes.g, lobes.b)), 0.0)) * weight;
    const float3 LUMA = float3(0.5, 1.0, 0.5);
    float4 around = float4(dot(b, LUMA), dot(d, LUMA), dot(f, LUMA), dot(h, LUMA));
    float middle = dot(e, LUMA);
    float least = min(min(min(around.x, around.y), min(around.z, around.w)), middle);
    float most = max(max(max(around.x, around.y), max(around.z, around.w)), middle);
    float noise = saturate(abs(dot(around, 0.25) - middle) / max(most - least, 1e-5));
    lobe *= 1.0 - detail * noise;
    return ((b + d + f + h) * lobe + e) / (4.0 * lobe + 1.0);
}

// Sharpening of the brightness alone, an unsharp mask, of the pixel `e` at `p`: its luma less
// that of four filtered reads half the radius off to each corner (at a radius of 1 the nine
// pixels weighed 1 2 1 / 2 4 2 / 1 2 1), the same change to each channel, so that hues stay.
float3 luma_sharpen(int2 p, float3 e) {
    float2 size = float2(last + 1);
    float2 middle = float2(p) + 0.5;
    float around = 0.0;
    for (int i = 0; i < 4; i++) {
        float2 corner = float2(i & 1, i >> 1) - 0.5;
        float2 at = (middle + corner * radius) / size;
        around += luma_of(coded(picture.SampleLevel(smooth, at, 0.0).rgb)) * 0.25;
    }
    return e + clamp((luma_of(e) - around) * weight, -detail, detail);
}

float4 ps(float4 position : SV_Position) : SV_Target {
    int2 p = int2(position.xy);
    float4 colour = picture.Load(int3(p, 0));
    float3 rgb = coded(colour.rgb);
    if (sharpener == 1) {
        rgb = lerp(rgb, cas(p, rgb / top) * top, detail);
    } else if (sharpener == 2) {
        rgb = rcas(p, rgb / top) * top;
    } else if (sharpener == 3) {
        rgb = luma_sharpen(p, rgb);
    }
    if (vibrance != 0.0) {
        float luma = luma_of(rgb);
        float saturation = max(rgb.r, max(rgb.g, rgb.b)) - min(rgb.r, min(rgb.g, rgb.b));
        rgb = luma + (rgb - luma) * (1.0 + vibrance * balance * (1.0 - saturate(saturation)));
    }
    return float4(stored(rgb), colour.a);
}
