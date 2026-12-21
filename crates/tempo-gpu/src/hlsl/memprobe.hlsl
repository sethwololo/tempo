ByteAddressBuffer src : register(t0);
RWByteAddressBuffer dst : register(u0);
cbuffer c : register(b0) { uint stride; uint probe; uint write; uint mark; };
[numthreads(256, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (write == 2) {
        dst.Store4(id.x * 16, uint4(id.x, 0, mark, id.x * 4));
        return;
    }
    if (write == 3) {
        dst.Store(id.x * 4, id.x);
        return;
    }
    if (write != 0) {
        for (uint k = 0; k < 16; k++) {
            uint e = id.x + k * stride;
            dst.Store4(e * 16, uint4(id.x, k, mark, e * 4));
        }
        return;
    }
    uint4 acc = 0;
    for (uint k = 0; k < 16; k++) {
        acc ^= src.Load4((id.x + k * stride) * 16);
    }
    if (id.x == 0) {
        dst.Store4(0, src.Load4(probe));
    }
    if (all(acc == uint4(1, 2, 3, 0x5eed))) {
        dst.Store4(16, acc);
    }
}
