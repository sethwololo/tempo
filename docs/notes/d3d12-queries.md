# Queries

## The title makes four occlusion query heaps of 2460 queries, each with a readback buffer of 8 bytes a query

A function at +0x2481ab0.. picks the heap type from the kind of query it holds (kind 1:
type 0 `OCCLUSION`; kind 4: type 2 `TIMESTAMP`), fills a `D3D12_QUERY_HEAP_DESC` (type, count from
its object, node mask 1) and calls the device's table entry at +0x138 (slot 39, `CreateQueryHeap`
as on the PC) with the IID {0D9658AE-ED45-469E-A61D-970EC583CAB4} (`IID_ID3D12QueryHeap` in the
Windows SDK's `d3d12.h`). Then it calls the entry at +0xd8 (slot 27, `CreateCommittedResource` as
on the PC) with heap properties from `.rdata` (+0x61e0708: type 3 `READBACK`, CPU page property 0,
pool 0, creation node mask 1) and visible node mask 1, heap flags 0, a buffer description of
width = count x (a size from its object), initial state 0x400 (`D3D12_RESOURCE_STATE_COPY_DEST`),
no clear value, and `IID_ID3D12Resource`. A negative HRESULT releases the heap.

In our run: four times type 0 with 2460 queries, each with a readback buffer of 19680 bytes
(2460 x 8).

Source: observed: the title disassembled at +0x2481ade..+0x2481bf1, the IID and heap properties
read from the file, the calls logged by `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_query_heap_desc,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_query_heap_type,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createcommittedresource,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_resource_states.
Used by: `tempo_gpu::query::CreateQueryHeap`, `tempo_gpu::resource::CreateCommittedResource`.
