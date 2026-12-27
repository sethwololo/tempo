// Our own program, written from a functional sheet (docs/notes/own-shaders.md: its writer never saw the
// program it stands for). GPL-3.0-or-later.
//
// Each screen tile has its rays sorted into 8 bins, already counted. This pass writes where each bin
// starts inside its tile's rays, and cuts every bin into batches of up to 32 rays: one record per batch,
// in one dense list for the whole screen, whose length is a counter in GPU memory.
//
// Version 2: 64 tiles can make 100,000 records, very unevenly, so the group sums its 512 cells (a bin of
// a tile), takes one range of the list, and shares the writing equally among its threads.

// Threads that write side by side. They follow the same path and their stores fall on neighbouring
// addresses, which the caches merge. 1 gives each thread a slice of its own. A power of two up to 64.
#ifndef TEAM
#define TEAM 4
#endif
// Stores of one thread per turn of the loop.
#ifndef UNROLL
#define UNROLL 16
#endif
#define CHUNK (TEAM * UNROLL)
#define TEAMS (64 / TEAM)

cbuffer UserData : register(b0, space0) { uint4 ud[2]; }
ByteAddressBuffer slot_tables : register(t252, space1);
ByteAddressBuffer slot_shifts : register(t253, space1);
// NULL_SLOT, the null descriptor, and HEAP_VIEW, a raw view of the whole heap, differ by the size of the
// host's view heap: the build gives them.
#define FIRST_GROUP (ud[1].z)

static const uint BINS = 8;
static const uint CELLS = 64 * BINS;
static const uint RAY_MASK = 0x07FFFFFFu; // a record's first ray; the 5 bits above are a last batch's size

// Sums carry two numbers: batches in the low 20 bits (at most 512 cells of 1024), cells in use above.
static const uint ONE_CELL = 1u << 20;
static const uint BATCH_MASK = ONE_CELL - 1;

groupshared uint g_cell_batches[CELLS]; // by bin, then by tile: the order of the list
groupshared uint g_cell_head[CELLS];    // the cell's first ray, and its ray count in the top 5 bits
groupshared uint g_sum[64];             // of 8 cells in a row
groupshared uint g_first[CELLS + 1];    // cells in use only: the first record of each, then the total
groupshared uint g_head[CELLS];
groupshared uint g_next;                // where the group's range of the list begins

// The table's word for descriptor i.
uint entry(uint i) { return slot_tables.Load(((ud[1].y + i * 32u) >> 5) << 2); }

[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint lane : SV_GroupIndex)
{
    // Every handle comes from constants, so all of them are uniform.
    const uint counter_entry = entry(2);
    const uint cb_entry = entry(4);
    Buffer<float4> counts = ResourceDescriptorHeap[min(entry(0), NULL_SLOT)];
    RWBuffer<float4> records = ResourceDescriptorHeap[min(entry(1), NULL_SLOT)];
    RWByteAddressBuffer counter = ResourceDescriptorHeap[min(counter_entry, NULL_SLOT)];
    RWBuffer<float4> starts = ResourceDescriptorHeap[min(entry(3), NULL_SLOT)];
    const bool cb_raw = (cb_entry >> 31) != 0;
    ByteAddressBuffer cb = ResourceDescriptorHeap[cb_raw ? HEAP_VIEW : min(cb_entry, NULL_SLOT)];
    const uint cb_base = cb_raw ? cb_entry << 4 : 0;
    const uint counter_byte = (counter_entry >> 31) != 0
        ? counter_entry << 4
        : slot_shifts.Load(min(counter_entry, 2097151u) << 2);
    const uint2 grid = cb.Load2(cb_base + 144);
    const uint rays_per_tile = cb.Load(cb_base + 500);
    const uint tile = (group.x + FIRST_GROUP) * 64 + lane;

    // 1. Each thread reads its tile. A tile outside the grid counts as empty.
    uint n[BINS] = { 0, 0, 0, 0, 0, 0, 0, 0 };
    uint start[BINS] = { 0, 0, 0, 0, 0, 0, 0, 0 };
    if (tile < grid.x * grid.y)
    {
        // All the loads before any use, so they are one wait and not eight.
        [unroll] for (uint b = 0; b < BINS; ++b)
            n[b] = asuint(counts[tile * BINS + b].x);
        [unroll] for (uint c = 1; c < BINS; ++c)
            start[c] = start[c - 1] + n[c - 1];
        [unroll] for (uint d = 0; d < BINS; ++d)
            starts[tile * BINS + d] = asfloat(start[d]).xxxx;
    }
    const uint tile_base = (tile * rays_per_tile) << 15; // the bits past 32 are meant to be lost
    [unroll] for (uint bin = 0; bin < BINS; ++bin)
    {
        g_cell_batches[bin * 64 + lane] = (n[bin] + 31) >> 5;
        g_cell_head[bin * 64 + lane] = ((tile_base + start[bin]) & RAY_MASK) | (n[bin] << 27);
    }
    GroupMemoryBarrierWithGroupSync();

    // 2. Running sums over the cells: 8 in a row by each thread, then over the threads.
    uint batches[8], head[8], before[8];
    uint sum = 0;
    [unroll] for (uint i = 0; i < 8; ++i)
    {
        batches[i] = g_cell_batches[lane * 8 + i];
        head[i] = g_cell_head[lane * 8 + i];
        before[i] = sum;
        sum += batches[i] + (batches[i] != 0 ? ONE_CELL : 0);
    }
    g_sum[lane] = sum;
    GroupMemoryBarrierWithGroupSync();

    uint lanes_before = 0;
    uint all = 0;
    [unroll] for (uint t = 0; t < 64; ++t)
    {
        const uint s = g_sum[t];
        lanes_before += t < lane ? s : 0;
        all += s;
    }
    const uint total = all & BATCH_MASK;
    const uint cells = all / ONE_CELL;

    // 3. Keep the cells in use, close together, so that a writer never steps over empty ones.
    [unroll] for (uint j = 0; j < 8; ++j)
    {
        before[j] += lanes_before;
        if (batches[j] != 0)
        {
            g_first[before[j] / ONE_CELL] = before[j] & BATCH_MASK;
            g_head[before[j] / ONE_CELL] = head[j];
        }
    }
    if (lane == 0)
    {
        g_first[cells] = total;
        uint old = 0;
        if (total != 0)
            counter.InterlockedAdd(counter_byte, total, old);
        g_next = old;
    }
    GroupMemoryBarrierWithGroupSync();
    if (total == 0)
        return;
    const uint next = g_next;

    // 4. The last record of each cell, the only one with a size (0 for a full batch), is written apart:
    // the long loop below is then free of that test.
    [unroll] for (uint l = 0; l < 8; ++l)
    {
        const uint last_batch = batches[l] - 1;
        if (batches[l] != 0)
            records[next + (before[l] & BATCH_MASK) + last_batch] =
                asfloat(((head[l] + 32 * last_batch) & RAY_MASK) | (head[l] & ~RAY_MASK)).xxxx;
    }

    // 5. All the others. A team takes an equal slice of the range, whatever cells it falls on, and its
    // threads write every TEAM-th record of it.
    const uint member = lane % TEAM;
    const uint slice = (total + TEAMS - 1) / TEAMS;
    uint pos = min(lane / TEAM * slice, total);
    const uint end = min(pos + slice, total);

    // The cell of the slice's first record: the last one that begins at or before it.
    uint cell = 0;
    [unroll] for (uint step = CELLS / 2; step != 0; step >>= 1)
        cell += and(cell + step < cells, g_first[cell + step] <= pos) ? step : 0;
    uint last = g_first[cell + 1] - 1;
    uint ray = g_head[cell] + 32 * (pos - g_first[cell] + member);

    [loop] while (pos < end)
    {
        const uint stop = min(last, end);
        const uint at = next + pos + member;
        // One path for the whole wave, so that it never pays for both.
        if (WaveActiveAllTrue(pos + CHUNK <= stop))
        {
            [unroll] for (uint u = 0; u < UNROLL; ++u)
                records[at + u * TEAM] = asfloat((ray + u * TEAM * 32) & RAY_MASK).xxxx;
        }
        else
        {
            [unroll] for (uint v = 0; v < UNROLL; ++v)
                if (pos + member + v * TEAM < stop)
                    records[at + v * TEAM] = asfloat((ray + v * TEAM * 32) & RAY_MASK).xxxx;
        }

        if (pos + CHUNK < stop)
        {
            pos += CHUNK;
            ray += CHUNK * 32;
        }
        else
        {
            // This cell is done, or the slice is: then the next cell begins at or past its end.
            pos = last + 1;
            ++cell;
            if (pos < end)
            {
                last = g_first[cell + 1] - 1;
                ray = g_head[cell] + 32 * member;
            }
        }
    }
}
