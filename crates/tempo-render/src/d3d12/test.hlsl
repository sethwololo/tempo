// The programs of the crate's own tests (`d3d12::testing::compile`). They find what they read by
// its slot in the view heap, as the title's do.

struct Draw
{
    uint corners; // the view of the corners, a buffer
    uint picture; // the view of the picture
};

struct Place
{
    float4 box; // left, top, right, bottom in the target, 0 to 1
    float depth;
    uint number;
};

ConstantBuffer<Draw> draw : register(b0, space0);
ConstantBuffer<Place> place : register(b1, space1);

float4 corner(uint vertex)
{
    ByteAddressBuffer corners = ResourceDescriptorHeap[NonUniformResourceIndex(draw.corners)];
    float2 at = asfloat(corners.Load2(8 * vertex));
    float2 to = lerp(place.box.xy, place.box.zw, at);
    return float4(2 * to.x - 1, 1 - 2 * to.y, place.depth, 1);
}

float4 vertex_main(uint vertex : SV_VertexID) : SV_Position
{
    return corner(vertex);
}

struct Vertex
{
    float4 at : SV_Position;
};

[outputtopology("triangle")]
[numthreads(1, 1, 1)]
void mesh_main(out vertices Vertex corners[4], out indices uint3 triangles[2])
{
    SetMeshOutputCounts(4, 2);
    // (The corners of the two triangles are in the buffer one after the other.)
    uint order[4] = { 0, 1, 2, 5 };
    for (uint n = 0; n < 4; n++)
        corners[n].at = corner(order[n]);
    triangles[0] = uint3(0, 1, 2);
    triangles[1] = uint3(2, 1, 3);
}

uint pixel_main(float4 at : SV_Position) : SV_Target
{
    Texture2DArray<uint> picture = ResourceDescriptorHeap[NonUniformResourceIndex(draw.picture)];
    uint2 texel = uint2(at.xy) & 7;
    return place.number << 16 | picture.Load(uint4(texel, 0, 0));
}

struct Paint
{
    uint picture; // the view to write
    uint value;
};

ConstantBuffer<Paint> paint : register(b0, space0);

[numthreads(8, 8, 1)]
void paint_main(uint2 at : SV_DispatchThreadID)
{
    RWTexture2DArray<uint> picture = ResourceDescriptorHeap[paint.picture];
    picture[uint3(at, 0)] = paint.value + 8 * at.y + at.x;
}
