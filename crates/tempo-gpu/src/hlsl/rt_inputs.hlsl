cbuffer C : register(b0) { uint words; uint bias; uint2 unused; };
ByteAddressBuffer source : register(t0);
RWByteAddressBuffer outb : register(u0);
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint at = 4u * id.x;
    if (at >= words) return;
    outb.Store4(4u * at, source.Load4(bias + 4u * at));
}
