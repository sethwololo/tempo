cbuffer C : register(b0) { float2 step; float dim; uint mode; };
Texture2D<float4> t : register(t0);
SamplerState s : register(s0);

struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

V vs(uint id : SV_VertexID) {
    V v;
    float2 uv = float2((id << 1) & 2, id & 2);
    v.uv = uv;
    v.pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

float4 ps(V v) : SV_Target {
    if (mode == 0) {
        // A quarter texel is four by four of the source: four bilinear
        // taps, each between two by two of them.
        float3 c = t.SampleLevel(s, v.uv + step * float2(-1, -1), 0).rgb
                 + t.SampleLevel(s, v.uv + step * float2( 1, -1), 0).rgb
                 + t.SampleLevel(s, v.uv + step * float2(-1,  1), 0).rgb
                 + t.SampleLevel(s, v.uv + step * float2( 1,  1), 0).rgb;
        return float4(c * 0.25, 1);
    }
    if (mode == 3) {
        return float4(t.SampleLevel(s, v.uv, 0).rgb * dim, 1);
    }
    // Across (1) or down (2): `step` is a texel that way.
    float3 c = 0;
    float total = 0;
    [unroll] for (int i = -14; i <= 14; i++) {
        float w = exp(-(i * i) / 72.0);
        c += t.SampleLevel(s, v.uv + step * i, 0).rgb * w;
        total += w;
    }
    return float4(c / total, 1);
}
