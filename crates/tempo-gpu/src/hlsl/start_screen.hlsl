// tempo's screen in the place of the title's plain one (`crate::start_screen`): the ground, the
// mark with its needle at a moment of its beat, and over both a picture of words.
cbuffer C : register(b0) {
    float2 middle;   // the middle of the mark, in pixels
    float unit;      // pixels to a unit of the mark's drawing
    float lean;      // the needle's, in radians from upright
    int2 origin;     // the words' picture: its left and top, its size (0: none)
    int2 extent;
    float3 ground;
    float pad0;
    float3 ivory;
    float pad1;
    float3 amber;
};
StructuredBuffer<uint> words : register(t0);

float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

// The distance to a box about `c`, `h` its half size; below 0 inside.
float box(float2 p, float2 c, float2 h) {
    float2 d = abs(p - c) - h;
    return max(d.x, d.y);
}

float4 ps(float4 pos : SV_Position) : SV_Target {
    // The mark's own units (`tempo_theme::mark`: assets/tempo-logo.svg), its middle at 100, 100.
    float2 p = (pos.xy - middle) / unit + 100.0;
    // The body: a line 4 wide along the edge of 46,165 86,35 114,35 154,165, its corners sharp.
    float side = dot(float2(abs(p.x - 100.0) - 54.0, p.y - 165.0), normalize(float2(130.0, -40.0)));
    float body = abs(max(side, max(p.y - 165.0, 35.0 - p.y))) - 2.0;
    float staff = box(p, float2(100.0, 88.5), float2(0.75, 42.5));
    // The needle, from its pivot up: turned upright.
    float2 q = p - float2(100.0, 135.0);
    float s, c;
    sincos(lean, s, c);
    q = float2(q.x * c + q.y * s, q.y * c - q.x * s);
    float needle = min(box(q, float2(0.0, -51.45), float2(2.5, 51.45)), length(q) - 7.0);

    float3 colour = lerp(ground, ivory, saturate(0.5 - min(body, staff) * unit));
    colour = lerp(colour, amber, saturate(0.5 - needle * unit));

    int2 at = int2(pos.xy) - origin;
    if (all(at >= 0) && all(at < extent)) {
        uint v = words[at.y * extent.x + at.x];
        float3 over = float3(v & 255, (v >> 8) & 255, (v >> 16) & 255) / 255.0;
        colour = over + colour * (1.0 - (v >> 24) / 255.0);
    }
    return float4(colour, 1.0);
}
