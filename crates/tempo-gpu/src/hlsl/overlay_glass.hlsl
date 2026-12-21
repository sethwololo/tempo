cbuffer C : register(b0) { int2 origin; int2 extent; uint mode; float white; };
StructuredBuffer<uint> p : register(t0);

float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

float3 pq(float3 nits) {
    float3 y = pow(saturate(nits / 10000.0), 2610.0 / 16384.0);
    return pow((3424.0 / 4096.0 + 2413.0 / 4096.0 * 32.0 * y)
             / (1.0 + 2392.0 / 4096.0 * 32.0 * y), 2523.0 / 4096.0 * 128.0);
}

float4 ps(float4 pos : SV_Position) : SV_Target {
    // Held inside the picture: the card also runs this for the neighbours of a pixel at the
    // scissor's edge (its 2x2 block), and the buffer, a root parameter, has no end it knows.
    int2 at = clamp(int2(pos.xy) - origin, int2(0, 0), extent - 1);
    uint v = p[at.y * extent.x + at.x];
    float a = (v >> 24) / 255.0;
    if (a == 0) discard;
    float3 c = saturate(float3(v & 255, (v >> 8) & 255, (v >> 16) & 255) / 255.0 / a);
    if (mode == 1) {
        // Linear light, 1.0 the display's SDR white.
        c = c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
    } else if (mode == 2) {
        // PQ in BT.2020, white at `white` nits.
        float3 l = pow(c, 2.2);
        c = pq(white * float3(
            dot(l, float3(0.6274039, 0.3292830, 0.0433131)),
            dot(l, float3(0.0690973, 0.9195404, 0.0113623)),
            dot(l, float3(0.0163914, 0.0880133, 0.8955953))));
    }
    return float4(c * a, a);
}
