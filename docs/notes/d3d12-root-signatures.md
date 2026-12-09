# Root signatures

## The title's builder DLL serializes its root signature with two flags the PC does not have, then creates it from the blob

`XboxBvhBuilder.dll`, right after its constructor, copies a 0x30-byte
`D3D12_VERSIONED_ROOT_SIGNATURE_DESC`, ORs 0x3000000 into its flags (+0x28, where every version of
the description keeps them), and calls `D3D12SerializeVersionedRootSignature` (imported from
`d3d12_xs`) with no error blob. Through the blob's table it then calls +0x20 (`GetBufferSize`),
+0x18 (`GetBufferPointer`) and later +0x10 (`Release`): the layout of `ID3DBlob`. With those bytes
it calls the device's table entry at +0x80 (slot 16, `CreateRootSignature` as on the PC) with node
mask 1, the IID {C54A6B66-72DF-4EE8-8BE5-A946A1429214} (`IID_ID3D12RootSignature` in the Windows
SDK's `d3d12.h`) and an out pointer, and then, when it has a name for it, the root signature's
entry at +0x30 (`SetName`, as on the PC).

The PC's root signature flags end at 0x800 (`SAMPLER_HEAP_DIRECTLY_INDEXED`), and the PC's
serializer refuses others; 0x1000000 and 0x2000000 are the console's. In our run the serialized root
signature was 156 bytes, and the host created it once those two flags were taken out.

`gpu` returns its own bytes from the serializer: the tag `tmp-rs` padded to 8 bytes, the console
flags (u32) and 4 zero bytes, then the host's serialization without them; `CreateRootSignature`
reads the flags back and keeps the rest, from which the host's root signature of each pipeline is
made (docs/notes/translation.md). Bytes without the tag were not made by `gpu`
(the title may bring root signatures serialized on the console), and decoding them panics, naming
their first bytes.

Source: observed: the DLL disassembled at +0xc2d0..+0xc3dc, the IID read from the file, the calls
logged by `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-d3d12serializeversionedrootsignature,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_root_signature_flags,
https://learn.microsoft.com/en-us/windows/win32/api/d3dcommon/nn-d3dcommon-id3d10blob.
Used by: `tempo_gpu::root::{D3D12SerializeVersionedRootSignature, CreateRootSignature, decode}`.
